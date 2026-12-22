use std::collections::HashMap;
use std::io::Cursor;
use std::sync::LazyLock;

const MAGIC: &[u8; 4] = b"MLRN";
const VERSION: u8 = 1;
const UNK_ID: usize = 1;
const CLS_ID: usize = 2;
const SEP_ID: usize = 3;
const MAX_PIECES: usize = 8;
const MASK_ID: usize = 4;

struct QMat {
    rows: usize,
    cols: usize,
    scales: Vec<f32>,
    data: Vec<i8>,
}

impl QMat {
    #[inline]
    fn row_dot(&self, row: usize, x: &[f32]) -> f32 {
        let off = row * self.cols;
        let slice = &self.data[off..off + self.cols];
        let mut sum = 0.0f32;
        for i in 0..self.cols {
            sum += (slice[i] as f32) * x[i];
        }
        sum * self.scales[row]
    }

    fn matvec_add(&self, x: &[f32], bias: &[f32], out: &mut [f32]) {
        for r in 0..self.rows {
            out[r] = self.row_dot(r, x) + bias[r];
        }
    }

    fn add_row_to(&self, row: usize, out: &mut [f32]) {
        let off = row * self.cols;
        let scale = self.scales[row];
        let slice = &self.data[off..off + self.cols];
        for i in 0..self.cols {
            out[i] += (slice[i] as f32) * scale;
        }
    }
}

struct Layer {
    q_w: QMat,
    q_b: Vec<f32>,
    k_w: QMat,
    k_b: Vec<f32>,
    v_w: QMat,
    v_b: Vec<f32>,
    o_w: QMat,
    o_b: Vec<f32>,
    attn_ln_w: Vec<f32>,
    attn_ln_b: Vec<f32>,
    ff1_w: QMat,
    ff1_b: Vec<f32>,
    ff2_w: QMat,
    ff2_b: Vec<f32>,
    ff_ln_w: Vec<f32>,
    ff_ln_b: Vec<f32>,
}

struct NeuralModel {
    hidden: usize,
    heads: usize,
    ff: usize,
    max_pos: usize,
    vocab: HashMap<String, usize>,
    word_emb: QMat,
    pos_emb: Vec<f32>,
    emb_ln_w: Vec<f32>,
    emb_ln_b: Vec<f32>,
    layers: Vec<Layer>,
    comma_w: Vec<f32>,
    comma_b: Vec<f32>,
    mlm_dense_w: QMat,
    mlm_dense_b: Vec<f32>,
    mlm_ln_w: Vec<f32>,
    mlm_ln_b: Vec<f32>,
    mlm_dec_w: QMat,
    mlm_dec_b: Vec<f32>,
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn u32(&mut self) -> u32 {
        let (b, rest) = self.0.split_at(4);
        self.0 = rest;
        u32::from_le_bytes(b.try_into().unwrap())
    }

    fn f32_vec(&mut self, len: usize) -> Vec<f32> {
        let bytes = len * 4;
        let (b, rest) = self.0.split_at(bytes);
        self.0 = rest;
        b.chunks_exact(4)
            .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
            .collect()
    }

    fn qmat(&mut self) -> QMat {
        let rows = self.u32() as usize;
        let cols = self.u32() as usize;
        let scales = self.f32_vec(rows);
        let len = rows * cols;
        let (b, rest) = self.0.split_at(len);
        self.0 = rest;
        let data = b.iter().map(|&u| u as i8).collect();
        QMat {
            rows,
            cols,
            scales,
            data,
        }
    }
}

static MODEL: LazyLock<NeuralModel> = LazyLock::new(|| {
    let bytes: &[u8] = include_bytes!("../../../app/keyboard-model/ru_neural.mln");
    #[cfg(test)]
    let candidate = std::env::var_os("ML_TEST_MODEL").map(|p| std::fs::read(p).unwrap());
    #[cfg(test)]
    let bytes = candidate.as_deref().unwrap_or(bytes);
    let raw = zstd::stream::decode_all(Cursor::new(bytes)).expect("invalid embedded ru_neural.mln");
    assert!(
        &raw[..4] == MAGIC && raw[4] == VERSION,
        "bad ru_neural header"
    );
    let mut r = Reader(&raw[5..]);
    let _vocab_size = r.u32() as usize;
    let hidden = r.u32() as usize;
    let num_layers = r.u32() as usize;
    let heads = r.u32() as usize;
    let ff = r.u32() as usize;
    let max_pos = r.u32() as usize;

    let vocab_bytes_len = r.u32() as usize;
    let (vb, rest) = r.0.split_at(vocab_bytes_len);
    r.0 = rest;
    let vocab_str = std::str::from_utf8(vb).expect("invalid vocab utf8");
    let mut vocab = HashMap::with_capacity(_vocab_size);
    for (idx, tok) in vocab_str.lines().enumerate() {
        vocab.insert(tok.to_owned(), idx);
    }

    let word_emb = r.qmat();
    let pos_emb = r.f32_vec(max_pos * hidden);
    let emb_ln_w = r.f32_vec(hidden);
    let emb_ln_b = r.f32_vec(hidden);

    let mut layers = Vec::with_capacity(num_layers);
    for _ in 0..num_layers {
        layers.push(Layer {
            q_w: r.qmat(),
            q_b: r.f32_vec(hidden),
            k_w: r.qmat(),
            k_b: r.f32_vec(hidden),
            v_w: r.qmat(),
            v_b: r.f32_vec(hidden),
            o_w: r.qmat(),
            o_b: r.f32_vec(hidden),
            attn_ln_w: r.f32_vec(hidden),
            attn_ln_b: r.f32_vec(hidden),
            ff1_w: r.qmat(),
            ff1_b: r.f32_vec(ff),
            ff2_w: r.qmat(),
            ff2_b: r.f32_vec(hidden),
            ff_ln_w: r.f32_vec(hidden),
            ff_ln_b: r.f32_vec(hidden),
        });
    }

    let comma_w = r.f32_vec(2 * hidden);
    let comma_b = r.f32_vec(2);
    let mlm_dense_w = r.qmat();
    let mlm_dense_b = r.f32_vec(hidden);
    let mlm_ln_w = r.f32_vec(hidden);
    let mlm_ln_b = r.f32_vec(hidden);
    let mlm_dec_w = r.qmat();
    let mlm_dec_b = r.f32_vec(_vocab_size);

    NeuralModel {
        hidden,
        heads,
        ff,
        max_pos,
        vocab,
        word_emb,
        pos_emb,
        emb_ln_w,
        emb_ln_b,
        layers,
        comma_w,
        comma_b,
        mlm_dense_w,
        mlm_dense_b,
        mlm_ln_w,
        mlm_ln_b,
        mlm_dec_w,
        mlm_dec_b,
    }
});

fn is_bert_punct(c: char) -> bool {
    let cp = c as u32;
    (33..=47).contains(&cp)
        || (58..=64).contains(&cp)
        || (91..=96).contains(&cp)
        || (123..=126).contains(&cp)
        || matches!(c, '«' | '»' | '—' | '–' | '“' | '”' | '№')
}

impl NeuralModel {
    fn wordpiece(&self, piece: &str, out: &mut Vec<usize>) {
        if piece.is_empty() {
            return;
        }
        let chars: Vec<usize> = piece
            .char_indices()
            .map(|(i, _)| i)
            .chain([piece.len()])
            .collect();
        let n = chars.len() - 1;
        let mut start = 0usize;
        let mut sub_ids = Vec::new();
        let mut key = String::with_capacity(piece.len() + 2);
        while start < n {
            let mut end = n;
            let mut found = None;
            while start < end {
                key.clear();
                if start > 0 {
                    key.push_str("##");
                }
                key.push_str(&piece[chars[start]..chars[end]]);
                if let Some(&id) = self.vocab.get(&key) {
                    found = Some(id);
                    break;
                }
                end -= 1;
            }
            let Some(id) = found else {
                out.push(UNK_ID);
                return;
            };
            sub_ids.push(id);
            start = end;
        }
        out.extend_from_slice(&sub_ids);
    }

    fn encode_token(&self, token: &str, out: &mut Vec<usize>) {
        let mut start = None;
        for (i, ch) in token.char_indices() {
            if ch.is_whitespace() {
                if let Some(s) = start.take() {
                    self.wordpiece(&token[s..i], out);
                }
            } else if is_bert_punct(ch) {
                if let Some(s) = start.take() {
                    self.wordpiece(&token[s..i], out);
                }
                let mut buf = [0u8; 4];
                self.wordpiece(ch.encode_utf8(&mut buf), out);
            } else if start.is_none() {
                start = Some(i);
            }
        }
        if let Some(s) = start {
            self.wordpiece(&token[s..], out);
        }
    }

    fn layer_norm(x: &mut [f32], w: &[f32], b: &[f32]) {
        let n = x.len() as f32;
        let mean = x.iter().sum::<f32>() / n;
        let var = x.iter().map(|&v| (v - mean) * (v - mean)).sum::<f32>() / n;
        let inv = 1.0 / (var + 1e-12).sqrt();
        for i in 0..x.len() {
            x[i] = (x[i] - mean) * inv * w[i] + b[i];
        }
    }

    #[inline]
    fn gelu(x: f32) -> f32 {
        0.5 * x * (1.0 + (0.7978845608 * (x + 0.044715 * x * x * x)).tanh())
    }

    fn forward(&self, ids: &[usize]) -> Vec<f32> {
        let seq = ids.len().min(self.max_pos);
        let h = self.hidden;
        let head_dim = h / self.heads;
        let scale = 1.0 / (head_dim as f32).sqrt();

        let mut x = vec![0.0f32; seq * h];
        for t in 0..seq {
            let dst = &mut x[t * h..(t + 1) * h];
            let pos = &self.pos_emb[t * h..(t + 1) * h];
            dst.copy_from_slice(pos);
            self.word_emb.add_row_to(ids[t], dst);
            Self::layer_norm(dst, &self.emb_ln_w, &self.emb_ln_b);
        }

        let mut q = vec![0.0f32; seq * h];
        let mut k = vec![0.0f32; seq * h];
        let mut v = vec![0.0f32; seq * h];
        let mut ctx = vec![0.0f32; seq * h];
        let mut scores = vec![0.0f32; seq];
        let mut proj = vec![0.0f32; h];
        let mut ff_buf = vec![0.0f32; self.ff];

        for layer in &self.layers {
            for t in 0..seq {
                let xt = &x[t * h..(t + 1) * h];
                layer
                    .q_w
                    .matvec_add(xt, &layer.q_b, &mut q[t * h..(t + 1) * h]);
                layer
                    .k_w
                    .matvec_add(xt, &layer.k_b, &mut k[t * h..(t + 1) * h]);
                layer
                    .v_w
                    .matvec_add(xt, &layer.v_b, &mut v[t * h..(t + 1) * h]);
            }

            for head in 0..self.heads {
                let off = head * head_dim;
                for t in 0..seq {
                    let qt = &q[t * h + off..t * h + off + head_dim];
                    let mut max_s = f32::NEG_INFINITY;
                    for s in 0..seq {
                        let ks = &k[s * h + off..s * h + off + head_dim];
                        let mut dot = 0.0f32;
                        for d in 0..head_dim {
                            dot += qt[d] * ks[d];
                        }
                        let val = dot * scale;
                        scores[s] = val;
                        if val > max_s {
                            max_s = val;
                        }
                    }
                    let mut sum_exp = 0.0f32;
                    for s in 0..seq {
                        let e = (scores[s] - max_s).exp();
                        scores[s] = e;
                        sum_exp += e;
                    }
                    let inv = 1.0 / sum_exp;
                    let out_t = &mut ctx[t * h + off..t * h + off + head_dim];
                    out_t.fill(0.0);
                    for s in 0..seq {
                        let w = scores[s] * inv;
                        let vs = &v[s * h + off..s * h + off + head_dim];
                        for d in 0..head_dim {
                            out_t[d] += w * vs[d];
                        }
                    }
                }
            }

            for t in 0..seq {
                layer
                    .o_w
                    .matvec_add(&ctx[t * h..(t + 1) * h], &layer.o_b, &mut proj);
                let xt = &mut x[t * h..(t + 1) * h];
                for i in 0..h {
                    xt[i] += proj[i];
                }
                Self::layer_norm(xt, &layer.attn_ln_w, &layer.attn_ln_b);

                layer.ff1_w.matvec_add(xt, &layer.ff1_b, &mut ff_buf);
                for val in &mut ff_buf {
                    *val = Self::gelu(*val);
                }
                layer.ff2_w.matvec_add(&ff_buf, &layer.ff2_b, &mut proj);
                for i in 0..h {
                    xt[i] += proj[i];
                }
                Self::layer_norm(xt, &layer.ff_ln_w, &layer.ff_ln_b);
            }
        }
        x
    }
}

pub struct Scores {
    pub values: Vec<f32>,
    single: Vec<bool>,
}

impl Scores {
    pub fn required_margin(&self, winner: usize) -> f32 {
        // Newly eligible fragmented alternatives need stronger evidence.
        if self.single[winner] && self.single.iter().filter(|&&one| one).count() >= 2 {
            1.8
        } else {
            4.0
        }
    }
}

/// Share a masked forward pass among candidates with the same WordPiece length.
pub fn score_candidates(words: &[&str], mask_idx: usize, candidates: &[&str]) -> Option<Scores> {
    if words.len() < 2 || mask_idx >= words.len() || candidates.len() < 2 {
        return None;
    }
    let m = &*MODEL;
    let mut pieces = Vec::new();
    for candidate in candidates {
        let mut ids = Vec::new();
        m.encode_token(candidate, &mut ids);
        // Bound latency for fragmented names and out-of-vocabulary words.
        if ids.len() > MAX_PIECES || ids.iter().any(|&id| id <= MASK_ID) {
            ids.clear();
        }
        pieces.push(ids);
    }
    if pieces.iter().filter(|p| !p.is_empty()).count() < 2 {
        return None;
    }
    let mut left = vec![];
    let mut right = vec![];
    for w in &words[..mask_idx] {
        m.encode_token(w, &mut left);
    }
    for w in &words[mask_idx + 1..] {
        m.encode_token(w, &mut right);
    }
    let mut scores = vec![f32::NEG_INFINITY; candidates.len()];
    let mut lengths = pieces.iter().map(Vec::len).filter(|&n| n > 0);
    let first = lengths.next()?;
    let mixed = lengths.any(|n| n != first);
    for len in 1..=MAX_PIECES {
        if !pieces.iter().any(|p| p.len() == len) {
            continue;
        }
        let room = m.max_pos.checked_sub(len + 2)?;
        let before = left
            .len()
            .min((room / 2).max(room.saturating_sub(right.len())));
        let mut ids = vec![CLS_ID];
        ids.extend_from_slice(&left[left.len() - before..]);
        let start = ids.len();
        ids.resize(start + len, MASK_ID);
        ids.extend(right.iter().take(room - before));
        ids.push(SEP_ID);
        let hidden = m.forward(&ids);
        for offset in 0..len {
            let at = (start + offset) * m.hidden;
            let logits = m.mask_output(&hidden[at..at + m.hidden]);
            // Raw logits from different mask positions have unrelated offsets.
            let norm = if mixed { m.log_partition(&logits) } else { 0.0 };
            for (i, p) in pieces.iter().enumerate().filter(|(_, p)| p.len() == len) {
                let id = p[offset];
                let score = m.mlm_dec_w.row_dot(id, &logits) + m.mlm_dec_b[id] - norm;
                if offset == 0 {
                    scores[i] = 0.0;
                }
                scores[i] += score / len as f32;
            }
        }
    }
    Some(Scores {
        values: scores,
        single: pieces.iter().map(|p| p.len() == 1).collect(),
    })
}

impl NeuralModel {
    fn mask_output(&self, hidden: &[f32]) -> Vec<f32> {
        let mut x = vec![0.0; self.hidden];
        self.mlm_dense_w
            .matvec_add(hidden, &self.mlm_dense_b, &mut x);
        for v in &mut x {
            *v = Self::gelu(*v);
        }
        Self::layer_norm(&mut x, &self.mlm_ln_w, &self.mlm_ln_b);
        x
    }

    fn log_partition(&self, x: &[f32]) -> f32 {
        let mut logits = vec![0.0; self.mlm_dec_b.len()];
        self.mlm_dec_w.matvec_add(x, &self.mlm_dec_b, &mut logits);
        let max = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        max + logits.iter().map(|v| (v - max).exp()).sum::<f32>().ln()
    }
}

#[cfg(test)]
fn pick_candidate(words: &[&str], mask_idx: usize, candidates: &[&str]) -> Option<usize> {
    let scores = score_candidates(words, mask_idx, candidates)?;
    let mut best = (0usize, f32::NEG_INFINITY);
    let mut second = f32::NEG_INFINITY;
    for (idx, score) in scores.values.into_iter().enumerate() {
        if score > best.1 {
            second = best.1;
            best = (idx, score);
        } else if score > second {
            second = score;
        }
    }
    (best.1 - second >= 0.4).then_some(best.0)
}

pub fn comma_positions(words: &[&str], threshold: f32) -> Vec<bool> {
    let mut result = vec![false; words.len()];
    if words.len() < 4 {
        return result;
    }
    let m = &*MODEL;
    let mut ids = Vec::with_capacity(words.len() * 2 + 2);
    ids.push(CLS_ID);
    let mut spans = Vec::with_capacity(words.len());
    for (i, &w) in words.iter().enumerate() {
        let before = ids.len();
        m.encode_token(w, &mut ids);
        if ids.len() + 1 >= m.max_pos {
            ids.truncate(before);
            break;
        }
        if ids.len() > before {
            spans.push((i, ids.len() - 1));
        }
    }
    ids.push(SEP_ID);
    if spans.len() < 3 {
        return result;
    }

    let hidden = m.forward(&ids);
    let h = m.hidden;
    for &(word_idx, tok_pos) in spans.iter().take(spans.len() - 1) {
        let xt = &hidden[tok_pos * h..(tok_pos + 1) * h];
        let mut l0 = m.comma_b[0];
        let mut l1 = m.comma_b[1];
        for i in 0..h {
            l0 += m.comma_w[i] * xt[i];
            l1 += m.comma_w[h + i] * xt[i];
        }
        let max_l = l0.max(l1);
        let e0 = (l0 - max_l).exp();
        let e1 = (l1 - max_l).exp();
        let prob = e1 / (e0 + e1);
        if prob >= threshold {
            result[word_idx] = true;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contextual_candidate_disambiguation() {
        assert_eq!(
            pick_candidate(&["он", "назвад", "цену"], 1, &["назвал", "назад"]),
            Some(0)
        );
        assert_eq!(
            pick_candidate(&["сделал", "шаг", "назвад"], 2, &["назвал", "назад"]),
            Some(1)
        );
        assert_eq!(
            pick_candidate(
                &["он", "пивет", "код", "на", "ноутбуке"],
                1,
                &["привет", "пишет"]
            ),
            Some(1)
        );
        assert_eq!(
            pick_candidate(
                &["пивет", "как", "у", "тебя", "дела"],
                0,
                &["привет", "пишет"]
            ),
            Some(0)
        );
    }

    #[test]
    fn contextual_commas_stay_conservative() {
        let commas = comma_positions(
            &[
                "Когда",
                "перемещаешь",
                "блоки",
                "то",
                "они",
                "меняются",
                "местами",
            ],
            0.95,
        );
        assert!(commas[2], "expected comma after 'блоки': {commas:?}");
        let chat = comma_positions(
            &[
                "Витя",
                "не",
                "пиши",
                "пока",
                "задачи",
                "я",
                "обновлю",
                "серв",
            ],
            0.95,
        );
        assert!(chat.iter().all(|&c| !c), "unexpected comma: {chat:?}");
    }

    #[test]
    fn fragmented_candidates_share_scores_without_unknown_tokens() {
        let options = ["привет", "программист", "программирование", "🧪"];
        let mut ids = Vec::new();
        MODEL.encode_token(options[2], &mut ids);
        assert!(ids.len() > 1 && ids.len() <= MAX_PIECES, "{ids:?}");
        let scores = score_candidates(&["изучаю", "слово"], 1, &options)
            .unwrap()
            .values;
        assert!(scores[0].is_finite() && scores[2].is_finite());
        assert_eq!(scores[3], f32::NEG_INFINITY);
        let mut reversed = options;
        reversed.reverse();
        let other = score_candidates(&["изучаю", "слово"], 1, &reversed)
            .unwrap()
            .values;
        assert_eq!(scores, other.into_iter().rev().collect::<Vec<_>>());
    }

    #[test]
    #[ignore = "requires local evaluation corpus"]
    fn holdout() {
        let corpus = std::fs::read_to_string(std::env::var_os("ML_TEST_CORPUS").unwrap()).unwrap();
        let lines: Vec<_> = corpus.lines().filter(|l| !l.trim().is_empty()).collect();
        let (mut n, mut tp, mut fp, mut missed) = (0, 0, 0, 0);
        let mut latencies = vec![];
        for line in lines.iter().skip(lines.len() * 95 / 100) {
            let mut labels = vec![];
            let mut words = vec![];
            for word in line.split_whitespace() {
                if word == "," {
                    if let Some(last) = labels.last_mut() {
                        *last = true;
                    }
                    continue;
                }
                let clean = word
                    .trim_end_matches(['.', '!', '?', ',', ':', ';'])
                    .to_lowercase();
                if !clean.is_empty() {
                    words.push(clean);
                    labels.push(word.ends_with(','));
                }
            }
            if words.len() < 4 {
                continue;
            }
            let refs = words.iter().map(String::as_str).collect::<Vec<_>>();
            let start = std::time::Instant::now();
            let pred = comma_positions(&refs, 0.95);
            latencies.push(start.elapsed().as_micros());
            for (&p, &g) in pred.iter().zip(&labels).take(labels.len() - 1) {
                match (p, g) {
                    (true, true) => tp += 1,
                    (true, false) => fp += 1,
                    (false, true) => missed += 1,
                    _ => {}
                }
            }
            n += 1;
            if n == 500 {
                break;
            }
        }
        assert_eq!(n, 500);
        assert!(tp > 0);
        latencies.sort_unstable();
        println!(
            "ML_METRICS {tp} {fp} {missed} median_us={} p95_us={}",
            latencies[250], latencies[475]
        );
    }
}
