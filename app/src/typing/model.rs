use std::io::Cursor;

const MAGIC: &[u8; 4] = b"MLKM";
const VERSION: u8 = 1;

pub struct ModelData {
    pub ru_zipf: String,
    pub ru_trigrams: Vec<u8>,
    pub ru_compounds: String,
    pub en_words: String,
    pub ru_confidence: Vec<u8>,
    pub ru_derived: String,
}

#[allow(dead_code)]
fn push_section(out: &mut Vec<u8>, bytes: &[u8]) -> Result<(), String> {
    let len = u32::try_from(bytes.len()).map_err(|_| "Model section too large".to_string())?;
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(bytes);
    Ok(())
}

fn take_section<'a>(rest: &mut &'a [u8]) -> Result<&'a [u8], String> {
    if rest.len() < 4 {
        return Err("Truncated model section length".into());
    }
    let (len_bytes, tail) = rest.split_at(4);
    let len = u32::from_le_bytes(len_bytes.try_into().unwrap()) as usize;
    if tail.len() < len {
        return Err("Truncated model section payload".into());
    }
    let (section, next) = tail.split_at(len);
    *rest = next;
    Ok(section)
}

#[allow(dead_code)]
pub fn encode(data: &ModelData) -> Result<Vec<u8>, String> {
    let mut raw = Vec::with_capacity(
        5 + 20
            + data.ru_zipf.len()
            + data.ru_trigrams.len()
            + data.ru_compounds.len()
            + data.en_words.len()
            + data.ru_confidence.len()
            + 4 + data.ru_derived.len(),
    );
    raw.extend_from_slice(MAGIC);
    raw.push(VERSION);
    push_section(&mut raw, data.ru_zipf.as_bytes())?;
    push_section(&mut raw, &data.ru_trigrams)?;
    push_section(&mut raw, data.ru_compounds.as_bytes())?;
    push_section(&mut raw, data.en_words.as_bytes())?;
    push_section(&mut raw, &data.ru_confidence)?;
    if !data.ru_derived.is_empty() {
        push_section(&mut raw, data.ru_derived.as_bytes())?;
    }
    zstd::stream::encode_all(Cursor::new(raw), 19).map_err(|e| e.to_string())
}

pub fn decode(compressed: &[u8]) -> Result<ModelData, String> {
    let raw = zstd::stream::decode_all(Cursor::new(compressed)).map_err(|e| e.to_string())?;
    if raw.len() < 5 || &raw[..4] != MAGIC || raw[4] != VERSION {
        return Err("Invalid model header".into());
    }
    let mut rest = &raw[5..];
    let ru_zipf = std::str::from_utf8(take_section(&mut rest)?)
        .map_err(|e| e.to_string())?
        .to_owned();
    let ru_trigrams = take_section(&mut rest)?.to_vec();
    let ru_compounds = std::str::from_utf8(take_section(&mut rest)?)
        .map_err(|e| e.to_string())?
        .to_owned();
    let en_words = std::str::from_utf8(take_section(&mut rest)?)
        .map_err(|e| e.to_string())?
        .to_owned();
    let ru_confidence = take_section(&mut rest)?.to_vec();
    let ru_derived = if rest.is_empty() {
        String::new()
    } else {
        String::from_utf8(take_section(&mut rest)?.to_vec()).map_err(|e| e.to_string())?
    };
    if !rest.is_empty() {
        return Err("Trailing bytes in model".into());
    }
    Ok(ModelData {
        ru_zipf,
        ru_trigrams,
        ru_compounds,
        en_words,
        ru_confidence,
        ru_derived,
    })
}
