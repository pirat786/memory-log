use serde::{Deserialize, Serialize};

/// Секунды Unix (UTC).
pub type Timestamp = i64;

fn default_true() -> bool {
    true
}

/// Один «снимок» активности: что было на экране в момент `ts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sample {
    pub ts: Timestamp,
    pub app: String,
    pub title: String,
    /// Сколько секунд назад пользователь в последний раз трогал мышь или клавиатуру.
    pub idle_secs: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivityEvent {
    Window(Sample),
    Break(Timestamp),
    Idle(Timestamp),
}

impl ActivityEvent {
    pub fn timestamp(&self) -> Timestamp {
        match self {
            Self::Window(sample) => sample.ts,
            Self::Break(ts) | Self::Idle(ts) => *ts,
        }
    }
}

/// Текст, скопированный в буфер обмена, и программа, из которой его скопировали.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipEntry {
    pub ts: Timestamp,
    pub app: String,
    pub text: String,
}

/// Отметка «запомнить это», поставленная пользователем.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bookmark {
    pub ts: Timestamp,
    pub app: String,
    pub title: String,
    pub note: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Work,
    Communication,
    Social,
    Entertainment,
    Shopping,
    Study,
    Games,
    Other,
}

impl Category {
    pub fn as_str(self) -> &'static str {
        match self {
            Category::Work => "work",
            Category::Communication => "communication",
            Category::Social => "social",
            Category::Entertainment => "entertainment",
            Category::Shopping => "shopping",
            Category::Study => "study",
            Category::Games => "games",
            Category::Other => "other",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "work" => Category::Work,
            "communication" => Category::Communication,
            "social" => Category::Social,
            "entertainment" => Category::Entertainment,
            "shopping" => Category::Shopping,
            "study" => Category::Study,
            "games" => Category::Games,
            "other" => Category::Other,
            _ => return None,
        })
    }
}

/// Снимок состояния ПК. Трафик (`net_rx`, `net_tx`) — байты за интервал с прошлого снимка.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SystemSample {
    pub ts: Timestamp,
    pub cpu_pct: f32,
    pub mem_pct: f32,
    pub mem_used_mb: u32,
    pub net_rx: u64,
    pub net_tx: u64,
    pub disk_free_gb: Option<f32>,
    pub battery_pct: Option<u8>,
    pub on_battery: Option<bool>,
    pub temp_c: Option<f32>,
    pub uptime_s: u64,
}

/// Нагрузка одной программы (все её процессы вместе) в момент снимка.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProcSample {
    pub ts: Timestamp,
    pub name: String,
    pub cpu_pct: f32,
    pub mem_mb: u32,
}

/// Дневная цель: не больше N минут в категории.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Goal {
    pub category: Category,
    pub limit_mins: u32,
}

/// Файл, появившийся в папке загрузок.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Download {
    pub name: String,
    pub size: u64,
    pub ts: Timestamp,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchHit {
    pub app: String,
    pub title: String,
    pub first_ts: Timestamp,
    pub last_ts: Timestamp,
    pub count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecordingSettings {
    pub clipboard_enabled: bool,
    pub retention_days: u32,
    pub excluded_apps: String,
    #[serde(default = "default_true")]
    pub record_urls: bool,
}

impl RecordingSettings {
    pub fn excludes(&self, app: &str) -> bool {
        let app = app.to_lowercase();
        let app = app.strip_suffix(".exe").unwrap_or(&app);
        self.excluded_apps.lines().any(|name| name == app)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverrideScope {
    Visit,
    Window,
    App,
}

impl OverrideScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Visit => "visit",
            Self::Window => "window",
            Self::App => "app",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CategoryOverride {
    pub scope: OverrideScope,
    pub ts: Timestamp,
    pub app: String,
    pub title: String,
    pub category: Option<Category>,
}

/// Непрерывный отрезок времени в одном окне.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub start: Timestamp,
    pub end: Timestamp,
    pub app: String,
    pub title: String,
    pub category: Category,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

impl Session {
    pub fn secs(&self) -> i64 {
        self.end - self.start
    }
}
