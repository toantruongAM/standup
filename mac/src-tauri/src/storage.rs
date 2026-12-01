//! Settings, passcode and break history, kept in the app's data folder.

use crate::engine::Config;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use chrono::{Local, TimeZone};
use pbkdf2::pbkdf2_hmac;
use rand::seq::SliceRandom;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

const ITERATIONS: u32 = 100_000;

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub work_minutes: f64,
    pub break_minutes: f64,
    pub long_every_minutes: f64,
    pub long_break_minutes: f64,
    pub snooze_minutes: f64,
    /// Snoozing a long break.
    pub long_snooze_minutes: f64,
    pub max_snoozes: u32,
    pub idle_minutes: f64,
    /// Last length typed into Pause breaks > Custom...
    pub custom_pause_minutes: i64,
    pub language: String,
    pub start_with_mac: bool,
    pub passcode_salt: String,
    pub passcode_hash: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            work_minutes: 60.0,
            break_minutes: 1.0,
            long_every_minutes: 180.0,
            long_break_minutes: 10.0,
            snooze_minutes: 2.0,
            long_snooze_minutes: 5.0,
            max_snoozes: 2,
            idle_minutes: 5.0,
            custom_pause_minutes: 45,
            language: "en".to_string(),
            start_with_mac: true,
            passcode_salt: String::new(),
            passcode_hash: String::new(),
        }
    }
}

impl Settings {
    pub fn load(path: &Path) -> Self {
        fs::read_to_string(path).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        fs::write(path, serde_json::to_string_pretty(self).expect("settings serialize"))
    }

    pub fn engine_config(&self) -> Config {
        Config {
            work_seconds: (self.work_minutes * 60.0) as i64,
            break_seconds: (self.break_minutes * 60.0) as i64,
            long_every_seconds: (self.long_every_minutes * 60.0) as i64,
            long_break_seconds: (self.long_break_minutes * 60.0) as i64,
            snooze_seconds: (self.snooze_minutes * 60.0) as i64,
            long_snooze_seconds: (self.long_snooze_minutes * 60.0) as i64,
            max_snoozes: self.max_snoozes,
        }
    }

    pub fn has_passcode(&self) -> bool {
        !self.passcode_hash.is_empty()
    }

    pub fn set_passcode(&mut self, passcode: &str) {
        let mut salt = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut salt);
        self.passcode_salt = STANDARD.encode(salt);
        self.passcode_hash = STANDARD.encode(derive(passcode, &salt));
    }

    pub fn check_passcode(&self, passcode: &str) -> bool {
        let (Ok(salt), Ok(expected)) = (STANDARD.decode(&self.passcode_salt), STANDARD.decode(&self.passcode_hash)) else {
            return false;
        };
        let actual = derive(passcode, &salt);
        expected.len() == actual.len() && expected.iter().zip(actual.iter()).fold(0u8, |d, (a, b)| d | (a ^ b)) == 0
    }
}

fn derive(passcode: &str, salt: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    pbkdf2_hmac::<Sha256>(passcode.as_bytes(), salt, ITERATIONS, &mut out);
    out
}

#[derive(Clone, Default, Serialize)]
pub struct DayStats {
    pub date: String,
    pub breaks: u32,
    pub snoozes: u32,
    pub break_seconds: i64,
}

/// An append-only CSV: local time, "break" or "snooze", seconds. Same format as the Windows app.
pub struct History {
    path: PathBuf,
    days: BTreeMap<String, DayStats>,
}

impl History {
    pub fn load(path: PathBuf) -> Self {
        let mut history = History { path, days: BTreeMap::new() };
        if let Ok(text) = fs::read_to_string(&history.path) {
            for line in text.lines() {
                let parts: Vec<&str> = line.split(',').collect();
                if parts.len() != 3 || parts[0].len() < 10 || !parts[0].is_char_boundary(10) {
                    continue;
                }
                if let Ok(seconds) = parts[2].parse::<i64>() {
                    history.count(&parts[0][..10], parts[1], seconds);
                }
            }
        }
        history
    }

    pub fn all(&self) -> Vec<DayStats> {
        self.days.values().cloned().collect()
    }

    pub fn record(&mut self, at_ms: i64, kind: &str, seconds: i64) {
        let Some(local) = Local.timestamp_millis_opt(at_ms).single() else { return };
        let stamp = local.format("%Y-%m-%dT%H:%M:%S").to_string();
        self.count(&stamp[..10], kind, seconds);
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&self.path) {
            let _ = writeln!(file, "{stamp},{kind},{seconds}");
        }
    }

    fn count(&mut self, date: &str, kind: &str, seconds: i64) {
        if kind != "break" && kind != "snooze" {
            return;
        }
        let day = self.days.entry(date.to_string()).or_insert_with(|| DayStats { date: date.to_string(), ..DayStats::default() });
        if kind == "break" {
            day.breaks += 1;
            day.break_seconds += seconds;
        } else {
            day.snoozes += 1;
        }
    }
}

/// Built-in pictures are 1200 x 740 with no caption: the break page draws the caption under
/// them, in the chosen language (caption.<name> in strings.json).
macro_rules! art {
    ($path:expr) => {
        include_bytes!(concat!("../../../art/", $path)) as &[u8]
    };
}

/// Short-break pictures with no words in them: one copy for every language.
const SHARED: [(&str, &[u8]); 19] = [
    ("dog02", art!("photos/shared/dog02.png")),
    ("dog03", art!("photos/shared/dog03.png")),
    ("dog04", art!("photos/shared/dog04.png")),
    ("dog05", art!("photos/shared/dog05.png")),
    ("dog06", art!("photos/shared/dog06.png")),
    ("baby01", art!("photos/shared/baby01.png")),
    ("baby03", art!("photos/shared/baby03.png")),
    ("baby04", art!("photos/shared/baby04.png")),
    ("babydog01", art!("photos/shared/babydog01.png")),
    ("cat01", art!("photos/shared/cat01.png")),
    ("cat04", art!("photos/shared/cat04.png")),
    ("cat05", art!("photos/shared/cat05.png")),
    ("babycat01", art!("photos/shared/babycat01.png")),
    ("baby05", art!("photos/shared/baby05.png")),
    ("baby06", art!("photos/shared/baby06.png")),
    ("dog07", art!("photos/shared/dog07.png")),
    ("dog08", art!("photos/shared/dog08.png")),
    ("hamster01", art!("photos/shared/hamster01.png")),
    ("penguin01", art!("photos/shared/penguin01.png")),
];

/// The few short-break pictures with words drawn in them (a sign, a mug, a box), per language.
macro_rules! with_words {
    ($lang:literal) => {
        [
            ("dog01", art!(concat!("photos/", $lang, "/dog01.png"))),
            ("baby02", art!(concat!("photos/", $lang, "/baby02.png"))),
            ("babydog02", art!(concat!("photos/", $lang, "/babydog02.png"))),
            ("cat02", art!(concat!("photos/", $lang, "/cat02.png"))),
            ("cat03", art!(concat!("photos/", $lang, "/cat03.png"))),
        ]
    };
}

const WITH_WORDS: [[(&str, &[u8]); 5]; 3] = [with_words!("en"), with_words!("es"), with_words!("vi")];

/// Long breaks have their own pictures of a dog exercising.
const LONG_PICTURES: [(&str, &[u8]); 6] = [
    ("jumping-jacks", art!("long/jumping-jacks.png")),
    ("push-ups", art!("long/push-ups.png")),
    ("side-stretch", art!("long/side-stretch.png")),
    ("jogging", art!("long/jogging.png")),
    ("barbell", art!("long/barbell.png")),
    ("squats", art!("long/squats.png")),
];

/// The built-in short-break pictures for a language: the shared ones and that language's own.
fn built_in_for(language: &str) -> Vec<(&'static str, &'static [u8])> {
    let own = match language {
        "es" => &WITH_WORDS[1],
        "vi" => &WITH_WORDS[2],
        _ => &WITH_WORDS[0],
    };
    SHARED.iter().chain(own.iter()).copied().collect()
}

/// How many short health sentences there are (fact.1 to fact.N in strings.json).
pub const FACTS: u32 = 10;

/// Deals the health sentences shown under the break picture like a shuffled deck: every one shows
/// once, in random order, before any repeats, and the same one never shows twice in a row.
#[derive(Default)]
pub struct FactDeck {
    left: Vec<u32>,
    last: u32,
}

impl FactDeck {
    /// The next sentence's key, such as "fact.7".
    pub fn next_key(&mut self) -> String {
        if self.left.is_empty() {
            let mut deck: Vec<u32> = (1..=FACTS).collect();
            deck.shuffle(&mut rand::thread_rng());
            if deck[0] == self.last {
                // The new deck would start with the one just shown: move it to the bottom.
                let first = deck.remove(0);
                deck.push(first);
            }
            self.left = deck;
        }
        self.last = self.left.remove(0);
        format!("fact.{}", self.last)
    }
}

/// A picture for the break page: a data URL, and the caption to draw under it (built-ins only).
pub struct Picture {
    pub url: String,
    pub caption_key: Option<String>,
}

fn built_in_picture(name: &str, bytes: &[u8]) -> Picture {
    Picture { url: format!("data:image/png;base64,{}", STANDARD.encode(bytes)), caption_key: Some(format!("caption.{name}")) }
}

const EXTENSIONS: [(&str, &str); 7] = [
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("gif", "image/gif"),
    ("webp", "image/webp"),
    ("heic", "image/heic"),
    ("bmp", "image/bmp"),
];

fn mime_for(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_lowercase();
    EXTENSIONS.iter().find(|(e, _)| *e == ext).map(|(_, m)| *m)
}

/// Built-in pictures plus anything the user adds.

pub struct PhotoPool {
    dir: PathBuf,
    last: Option<usize>,
    last_long: Option<usize>,
}

impl PhotoPool {
    pub fn new(dir: PathBuf) -> Self {
        let _ = fs::create_dir_all(&dir);
        PhotoPool { dir, last: None, last_long: None }
    }

    /// A dog exercising, for a long break, from their own set; never the same one twice in a row.
    pub fn next_long(&mut self) -> Picture {
        let mut pick = (random_u32() as usize) % LONG_PICTURES.len();
        if Some(pick) == self.last_long {
            pick = (pick + 1) % LONG_PICTURES.len();
        }
        self.last_long = Some(pick);
        let (name, bytes) = LONG_PICTURES[pick];
        built_in_picture(name, bytes)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn built_in_count(&self) -> usize {
        SHARED.len() + WITH_WORDS[0].len()
    }

    pub fn user_files(&self) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = fs::read_dir(&self.dir)
            .map(|entries| entries.flatten().map(|e| e.path()).filter(|p| mime_for(p).is_some()).collect())
            .unwrap_or_default();
        files.sort();
        files
    }

    /// Returns a picture for a short break, never the same one twice in a row.
    pub fn next(&mut self, language: &str) -> Option<Picture> {
        let built_in = built_in_for(language);
        let files = self.user_files();
        let total = built_in.len() + files.len();
        let mut pick = (random_u32() as usize) % total;
        if total > 1 && Some(pick) == self.last {
            pick = (pick + 1) % total;
        }
        self.last = Some(pick);

        if pick < built_in.len() {
            let (name, bytes) = built_in[pick];
            return Some(built_in_picture(name, bytes));
        }
        // Your own pictures show as they are, with no caption.
        let path = &files[pick - built_in.len()];
        let bytes = fs::read(path).ok()?;
        Some(Picture { url: format!("data:{};base64,{}", mime_for(path)?, STANDARD.encode(bytes)), caption_key: None })
    }

    pub fn add(&self, name: &str, base64_data: &str) -> Result<(), String> {
        let safe = Path::new(name).file_name().ok_or("That file has no name.")?;
        if mime_for(Path::new(safe)).is_none() {
            return Err(format!("{name} isn't a picture type StandUp can use."));
        }
        let bytes = STANDARD.decode(base64_data).map_err(|e| e.to_string())?;
        let mut target = self.dir.join(safe);
        let mut n = 2;
        while target.exists() {
            let stem = Path::new(safe).file_stem().and_then(|s| s.to_str()).unwrap_or("picture");
            let ext = Path::new(safe).extension().and_then(|s| s.to_str()).unwrap_or("png");
            target = self.dir.join(format!("{stem} ({n}).{ext}"));
            n += 1;
        }
        fs::write(target, bytes).map_err(|e| e.to_string())
    }
}

fn random_u32() -> u32 {
    rand::thread_rng().next_u32()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passcode_round_trip() {
        let mut s = Settings::default();
        assert!(!s.has_passcode());
        s.set_passcode("4321");
        assert!(s.has_passcode());
        assert!(s.check_passcode("4321"));
        assert!(!s.check_passcode("1234"));
    }

    #[test]
    fn history_skips_bad_lines_and_counts_days() {
        let path = std::env::temp_dir().join(format!("standup-history-{}.csv", std::process::id()));
        fs::write(&path, "2026-11-07T10:00:00,break,120\ngarbage\n2026-11-08T09:00:00,break,120\n2026-11-08T09:01:00,snooze,120\n2026-11-08T10:00:00,break,120\n").unwrap();
        let days = History::load(path.clone()).all();
        fs::remove_file(path).unwrap();
        assert_eq!(days.len(), 2);
        assert_eq!(days[1].date, "2026-11-08");
        assert_eq!((days[1].breaks, days[1].snoozes, days[1].break_seconds), (2, 1, 240));
    }

    #[test]
    fn picture_names_cannot_escape_the_folder() {
        let dir = std::env::temp_dir().join(format!("standup-photos-{}", std::process::id()));
        let pool = PhotoPool::new(dir.clone());
        pool.add("../../escape.png", &STANDARD.encode(b"x")).unwrap();
        assert!(dir.join("escape.png").exists());
        assert!(pool.add("notes.txt", &STANDARD.encode(b"x")).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn pictures_never_repeat_back_to_back() {
        let dir = std::env::temp_dir().join(format!("standup-pool-{}", std::process::id()));
        let mut pool = PhotoPool::new(dir.clone());
        let mut previous = String::new();
        let mut seen = std::collections::HashSet::new();
        for _ in 0..200 {
            let next = pool.next("vi").unwrap();
            assert_ne!(next.url, previous);
            let key = next.caption_key.expect("built-in pictures have a caption");
            assert!(crate::i18n::t("vi", &key) != key, "{key} has Vietnamese text");
            seen.insert(key);
            previous = next.url;
        }
        assert_eq!(seen.len(), 24, "19 shared pictures and 5 with Vietnamese words");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn health_sentences_are_dealt_like_a_shuffled_deck() {
        let mut deck = FactDeck::default();
        let dealt: Vec<String> = (0..FACTS * 5).map(|_| deck.next_key()).collect();
        for round in dealt.chunks(FACTS as usize) {
            let distinct: std::collections::HashSet<_> = round.iter().collect();
            assert_eq!(distinct.len(), FACTS as usize, "all of them before any repeats");
        }
        assert!(dealt.windows(2).all(|pair| pair[0] != pair[1]), "never twice in a row");
        assert!(dealt.iter().all(|key| crate::i18n::t("vi", key) != *key), "every sentence has Vietnamese text");
    }

    #[test]
    fn long_breaks_get_their_own_pictures_that_never_repeat_back_to_back() {
        let dir = std::env::temp_dir().join(format!("standup-long-{}", std::process::id()));
        let mut pool = PhotoPool::new(dir.clone());
        let short: Vec<String> = built_in_for("es").iter().map(|(_, b)| format!("data:image/png;base64,{}", STANDARD.encode(b))).collect();
        let mut previous = String::new();
        let mut seen = std::collections::HashSet::new();
        for _ in 0..60 {
            let next = pool.next_long();
            assert!(next.url.starts_with("data:image/png;base64,iVBORw0KGgo"), "a PNG file");
            assert!(!short.contains(&next.url), "not one of the short-break pictures");
            assert_ne!(next.url, previous);
            assert!(crate::i18n::t("es", next.caption_key.as_deref().unwrap()).contains('|'), "a two-line Spanish caption");
            seen.insert(next.url.clone());
            previous = next.url;
        }
        assert_eq!(seen.len(), LONG_PICTURES.len());
        fs::remove_dir_all(dir).unwrap();
    }
}
