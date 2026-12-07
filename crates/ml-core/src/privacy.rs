use crate::model::Sample;

pub const HIDDEN_APP: &str = "(скрыто)";

/// Прячет чувствительные окна ДО записи в базу: то, чего нет в базе, нельзя украсть.
pub struct PrivacyFilter {
    hidden_apps: Vec<String>,
    hidden_titles: Vec<String>,
}

impl Default for PrivacyFilter {
    fn default() -> Self {
        let lower = |items: &[&str]| items.iter().map(|s| s.to_lowercase()).collect();
        Self {
            hidden_apps: lower(&["keepass", "bitwarden", "1password", "lastpass"]),
            hidden_titles: lower(&[
                "password", "пароль", "банк", "bank", "incognito", "инкогнито", "private browsing",
            ]),
        }
    }
}

impl PrivacyFilter {
    pub fn new(hidden_apps: Vec<String>, hidden_titles: Vec<String>) -> Self {
        Self {
            hidden_apps: hidden_apps.into_iter().map(|s| s.to_lowercase()).collect(),
            hidden_titles: hidden_titles.into_iter().map(|s| s.to_lowercase()).collect(),
        }
    }

    pub fn apply(&self, mut sample: Sample) -> Sample {
        let app = sample.app.to_lowercase();
        let title = sample.title.to_lowercase();
        let url_hidden = sample
            .url
            .as_deref()
            .is_some_and(|u| {
                let lower = u.to_lowercase();
                self.hidden_titles.iter().any(|p| lower.contains(p))
            });
        let hidden = self.hidden_apps.iter().any(|p| app.contains(p))
            || self.hidden_titles.iter().any(|p| title.contains(p))
            || url_hidden;
        if hidden {
            sample.app = HIDDEN_APP.to_string();
            sample.title.clear();
            sample.url = None;
        }
        sample
    }
}

const SENSITIVE_QUERY_KEYS: &[&str] = &[
    "token", "key", "secret", "pass", "pwd", "auth", "code", "session", "sid", "sig", "cookie",
    "jwt", "credential",
];

/// Нормализует адрес из адресной строки браузера: оставляет только `http`/`https`,
/// убирает `user:pass@` и параметры запроса с токенами или ключами.
pub fn sanitize_url(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.is_empty() || t.len() > 1024 || t.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let (scheme, rest) = if let Some((s, r)) = t.split_once("://") {
        let lower = s.to_ascii_lowercase();
        if lower != "http" && lower != "https" {
            return None;
        }
        (lower, r.to_string())
    } else {
        let authority_part = t.split(['/', '?', '#']).next().unwrap_or("");
        let host_port = authority_part.rsplit_once('@').map_or(authority_part, |(_, h)| h);
        if let Some((before_colon, after_colon)) = host_port.split_once(':') {
            let port_valid = !after_colon.is_empty() && after_colon.chars().all(|c| c.is_ascii_digit());
            if !port_valid {
                return None;
            }
            if !before_colon.eq_ignore_ascii_case("localhost") && !before_colon.contains('.') {
                return None;
            }
        }
        let host = host_port.split(':').next().unwrap_or("");
        let valid_host = !host.is_empty()
            && !host.starts_with('.')
            && !host.ends_with('.')
            && (host.eq_ignore_ascii_case("localhost")
                || (host.contains('.')
                    && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')));
        if !valid_host {
            return None;
        }
        let scheme = if host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" {
            "http"
        } else {
            "https"
        };
        (scheme.to_string(), t.to_string())
    };

    let (before_frag, frag) = match rest.split_once('#') {
        Some((b, f)) => (b, Some(f)),
        None => (rest.as_str(), None),
    };
    let (before_query, query) = match before_frag.split_once('?') {
        Some((b, q)) => (b, Some(q)),
        None => (before_frag, None),
    };
    let (authority, path) = match before_query.split_once('/') {
        Some((a, p)) => (a, Some(p)),
        None => (before_query, None),
    };
    let clean_authority = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = clean_authority.split(':').next().unwrap_or("");
    if host.is_empty() {
        return None;
    }

    let mut out = format!("{scheme}://{clean_authority}");
    if let Some(p) = path {
        out.push('/');
        out.push_str(p);
    }
    if let Some(q) = query {
        let kept: Vec<&str> = q
            .split('&')
            .filter(|pair| {
                if pair.is_empty() {
                    return false;
                }
                let key = pair.split_once('=').map_or(*pair, |(k, _)| k).to_ascii_lowercase();
                !SENSITIVE_QUERY_KEYS.iter().any(|bad| key.contains(bad))
            })
            .collect();
        if !kept.is_empty() {
            out.push('?');
            out.push_str(&kept.join("&"));
        }
    }
    if let Some(f) = frag {
        if !f.is_empty() {
            out.push('#');
            out.push_str(f);
        }
    }
    Some(out)
}

/// Похоже ли скопированное на пароль или ключ: одно «слово» без пробелов, в котором перемешаны
/// строчные и заглавные буквы, цифры и знаки. Такие тексты в историю буфера не попадают.
/// Это эвристика: редкий пароль из одних букв она не поймает, а идентификатор вида `getUser2` пропустит.
pub fn looks_like_secret(text: &str) -> bool {
    let t = text.trim();
    let n = t.chars().count();
    if !(6..=128).contains(&n) || t.chars().any(char::is_whitespace) {
        return false;
    }
    let lower = t.to_lowercase();
    // Адреса, пути и почта на пароли не похожи.
    if lower.contains("://") || lower.starts_with("www.") || t.contains('/') || t.contains('\\') {
        return false;
    }
    if let Some((_, domain)) = t.split_once('@') {
        if domain.contains('.') && !domain.contains(|c: char| !c.is_alphanumeric() && c != '.' && c != '-') {
            return false;
        }
    }
    // «имя.расширение» — скорее файл или сайт.
    if let Some((_, ext)) = t.rsplit_once('.') {
        if (2..=5).contains(&ext.chars().count()) && ext.chars().all(|c| c.is_ascii_alphabetic()) {
            return false;
        }
    }
    let has = |f: fn(char) -> bool| t.chars().any(f);
    let classes = [
        has(char::is_lowercase),
        has(char::is_uppercase),
        has(|c| c.is_ascii_digit()),
        has(|c| !c.is_alphanumeric()),
    ]
    .iter()
    .filter(|&&b| b)
    .count();
    // Длинная строка из букв и цифр — вероятнее всего ключ или токен.
    classes >= 3 || (n >= 24 && classes >= 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_password_like_text() {
        for secret in ["P@ssw0rd!2024", "Xk9#mQ2$vL", "9f86d081884c7d659a2feaa0c55ad015", "Qwerty123!"] {
            assert!(looks_like_secret(secret), "{secret}");
        }
        for plain in [
            "привет", "Текст договора", "https://example.com/a?b=1", "report_final_2024.docx", "ivan@mail.ru",
            "C:\\Users\\a\\b.txt", "hello", "12345", "две строки\nтекста",
        ] {
            assert!(!looks_like_secret(plain), "{plain}");
        }
    }

    #[test]
    fn hides_sensitive_titles() {
        let f = PrivacyFilter::default();
        let s = Sample {
            ts: 0,
            app: "chrome".into(),
            title: "Мой банк — вход".into(),
            idle_secs: 0,
            url: Some("https://online.bank.example/login".into()),
        };
        let out = f.apply(s);
        assert_eq!(out.app, HIDDEN_APP);
        assert!(out.title.is_empty());
        assert!(out.url.is_none());
    }

    #[test]
    fn hides_sensitive_urls_even_with_neutral_title() {
        let f = PrivacyFilter::default();
        let s = Sample {
            ts: 0,
            app: "chrome".into(),
            title: "Welcome".into(),
            idle_secs: 0,
            url: Some("https://mybank.example/accounts".into()),
        };
        let out = f.apply(s);
        assert_eq!(out.app, HIDDEN_APP);
        assert!(out.url.is_none());
    }

    #[test]
    fn sanitizes_urls_and_strips_sensitive_params() {
        assert_eq!(
            sanitize_url("https://user:secret@example.com/app?page=2&access_token=abc&api_key=123"),
            Some("https://example.com/app?page=2".into())
        );
        assert_eq!(
            sanitize_url("https://example.com/cb?code=secret"),
            Some("https://example.com/cb".into())
        );
        assert_eq!(
            sanitize_url("github.com/pirat786/memory-log"),
            Some("https://github.com/pirat786/memory-log".into())
        );
        assert_eq!(
            sanitize_url("localhost:3000/dashboard"),
            Some("http://localhost:3000/dashboard".into())
        );
        assert_eq!(sanitize_url("chrome://settings"), None);
        assert_eq!(sanitize_url("file:///C:/Users/a.txt"), None);
        assert_eq!(sanitize_url("javascript:alert(1)"), None);
        assert_eq!(sanitize_url("about:blank"), None);
        assert_eq!(sanitize_url("не ссылка"), None);
    }
}
