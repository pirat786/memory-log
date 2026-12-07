//! Сайты по заголовкам вкладок браузера. Адреса страниц мы не читаем, поэтому узнаём только известные сайты.

/// Программы, которые считаем браузерами (имя процесса без `.exe`, в нижнем регистре).
const BROWSERS: &[&str] = &["chrome", "msedge", "firefox", "opera", "brave", "vivaldi", "browser", "arc"];

/// Фрагмент заголовка (в нижнем регистре) и название сайта. Более частные записи идут раньше общих.
const SITES: &[(&str, &str)] = &[
    ("youtube", "YouTube"),
    ("discord", "Discord"),
    ("github", "GitHub"),
    ("stack overflow", "Stack Overflow"),
    ("stackoverflow", "Stack Overflow"),
    ("twitch", "Twitch"),
    ("chatgpt", "ChatGPT"),
    ("claude", "Claude"),
    ("gmail", "Gmail"),
    ("google docs", "Google Docs"),
    ("google sheets", "Google Sheets"),
    ("google таблицы", "Google Sheets"),
    ("google документы", "Google Docs"),
    ("telegram", "Telegram"),
    ("whatsapp", "WhatsApp"),
    ("вконтакте", "VK"),
    ("vk.com", "VK"),
    ("instagram", "Instagram"),
    ("facebook", "Facebook"),
    ("tiktok", "TikTok"),
    ("reddit", "Reddit"),
    ("twitter", "X"),
    ("wikipedia", "Wikipedia"),
    ("википедия", "Wikipedia"),
    ("netflix", "Netflix"),
    ("kinopoisk", "Kinopoisk"),
    ("кинопоиск", "Kinopoisk"),
    ("rutube", "Rutube"),
    ("avito", "Avito"),
    ("авито", "Avito"),
    ("ozon", "Ozon"),
    ("wildberries", "Wildberries"),
    ("aliexpress", "AliExpress"),
    ("amazon", "Amazon"),
    ("ebay", "eBay"),
    ("яндекс", "Yandex"),
    ("yandex", "Yandex"),
    ("google", "Google"),
];

pub fn is_browser(app: &str) -> bool {
    BROWSERS.contains(&app.to_lowercase().as_str())
}

/// `None` — программа не браузер; `Some("")` — браузер, но сайт не узнан; иначе название сайта.
pub fn site_of(app: &str, title: &str) -> Option<&'static str> {
    if !is_browser(app) {
        return None;
    }
    let title = title.to_lowercase();
    Some(SITES.iter().find(|(needle, _)| title.contains(needle)).map_or("", |(_, name)| name))
}

const KNOWN_DOMAINS: &[(&str, &str)] = &[
    ("youtube.com", "YouTube"),
    ("youtu.be", "YouTube"),
    ("github.com", "GitHub"),
    ("stackoverflow.com", "Stack Overflow"),
    ("twitch.tv", "Twitch"),
    ("chatgpt.com", "ChatGPT"),
    ("chat.openai.com", "ChatGPT"),
    ("claude.ai", "Claude"),
    ("mail.google.com", "Gmail"),
    ("docs.google.com", "Google Docs"),
    ("sheets.google.com", "Google Sheets"),
    ("t.me", "Telegram"),
    ("web.telegram.org", "Telegram"),
    ("whatsapp.com", "WhatsApp"),
    ("vk.com", "VK"),
    ("instagram.com", "Instagram"),
    ("facebook.com", "Facebook"),
    ("tiktok.com", "TikTok"),
    ("reddit.com", "Reddit"),
    ("x.com", "X"),
    ("twitter.com", "X"),
    ("wikipedia.org", "Wikipedia"),
    ("netflix.com", "Netflix"),
    ("kinopoisk.ru", "Kinopoisk"),
    ("rutube.ru", "Rutube"),
    ("avito.ru", "Avito"),
    ("ozon.ru", "Ozon"),
    ("wildberries.ru", "Wildberries"),
    ("aliexpress.com", "AliExpress"),
    ("aliexpress.ru", "AliExpress"),
    ("amazon.com", "Amazon"),
    ("ebay.com", "eBay"),
    ("discord.com", "Discord"),
    ("ya.ru", "Yandex"),
    ("yandex.ru", "Yandex"),
    ("google.com", "Google"),
];

pub fn domain_from_url(url: &str) -> Option<String> {
    let trimmed = url.trim();
    let rest = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .or_else(|| {
            let lower = trimmed.to_ascii_lowercase();
            if lower.starts_with("https://") {
                Some(&trimmed[8..])
            } else if lower.starts_with("http://") {
                Some(&trimmed[7..])
            } else {
                None
            }
        })?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = host_port.split(':').next()?.to_ascii_lowercase();
    let clean = host.strip_prefix("www.").unwrap_or(&host);
    (!clean.is_empty()).then(|| clean.to_string())
}

pub fn site_of_url(url: &str) -> Option<String> {
    let domain = domain_from_url(url)?;
    if let Some((_, name)) = KNOWN_DOMAINS
        .iter()
        .find(|(d, _)| domain == *d || domain.ends_with(&format!(".{d}")))
    {
        return Some((*name).to_string());
    }
    Some(domain)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_known_sites_in_browsers_only() {
        assert_eq!(site_of("chrome", "Cats - YouTube"), Some("YouTube"));
        assert_eq!(site_of("msedge", "(3) Discord | @x"), Some("Discord"));
        assert_eq!(site_of("chrome", "Мой личный сайт"), Some(""));
        assert_eq!(site_of("explorer", "YouTube downloads"), None);
    }

    #[test]
    fn specific_beats_general() {
        assert_eq!(site_of("chrome", "How to X - Stack Overflow - Google"), Some("Stack Overflow"));
    }

    #[test]
    fn extracts_domain_and_site_from_url() {
        assert_eq!(domain_from_url("https://www.Habr.com:443/ru/articles/"), Some("habr.com".into()));
        assert_eq!(site_of_url("https://www.youtube.com/watch?v=1"), Some("YouTube".into()));
        assert_eq!(site_of_url("https://habr.com/ru/feed/"), Some("habr.com".into()));
        assert_eq!(site_of_url("chrome://settings"), None);
    }
}
