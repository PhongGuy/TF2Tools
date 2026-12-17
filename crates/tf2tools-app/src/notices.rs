//! The third-party licence and credit notices, compiled into the binary from the repo's `licenses/` folder
//! so every build carries them whatever the packager ships. Settings shows them.

use rust_embed::RustEmbed;

// `debug-embed` is on for the workspace, so dev builds embed the files too.
#[derive(RustEmbed)]
#[folder = "../../licenses/"]
struct Licences;

/// Plain titles for the notices we know; any other file is titled after its name.
const TITLES: &[(&str, &str)] = &[
    ("Inter-OFL.txt", "Inter font"),
    ("Lucide-ISC.txt", "Lucide icons"),
    ("HUD-option-schemas-MIT.txt", "HUD option schemas (MIT)"),
    ("mastercomfig-MIT.txt", "mastercomfig (MIT)"),
    ("hud-db-MIT.txt", "hud-db HUD list (MIT)"),
    ("GameBanana-notice.txt", "GameBanana"),
    ("serveme-notice.txt", "serveme.tf"),
    ("logstf-notice.txt", "logs.tf"),
    ("Valve-notice.txt", "Valve and Team Fortress 2"),
    ("rars-Apache-2.0.txt", "rars RAR reader (Apache-2.0)"),
    ("crosshairs-notice.txt", "Built-in crosshairs"),
    (THIRD_PARTY, "Rust crates TF2Tools is built from"),
];

/// The notices cargo-about generates for every linked crate; thousands of lines, so shown last.
const THIRD_PARTY: &str = "THIRD-PARTY-NOTICES.txt";

/// A notice over this many lines is long, like the generated crate notices.
const LONG_LINES: usize = 500;

/// One licence notice: its file under `licenses/`, a plain title and the full text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    file: String,
    title: String,
    text: String,
}

impl Notice {
    /// The file name under `licenses/`, such as `Inter-OFL.txt`.
    pub fn file(&self) -> &str {
        &self.file
    }

    /// What the notice covers, in player words.
    pub fn title(&self) -> &str {
        &self.title
    }

    /// The licence text, word for word.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Whether the text runs past `LONG_LINES`, so it is shown as a list of rows.
    pub fn is_long(&self) -> bool {
        self.text.lines().nth(LONG_LINES).is_some()
    }

    /// The text reflowed under its title, as rows no wider than `width`, with `advance`
    /// giving each character's width.
    pub fn lines(&self, width: f32, advance: impl FnMut(char) -> f32) -> Vec<String> {
        // The generated crate notices are structured lists, so only short ones reflow.
        if self.is_long() {
            return wrap_lines(&self.text, width, advance);
        }
        wrap_lines(&reflow(&self.text, &self.title), width, advance)
    }
}

// A line this long reads as prose hard-wrapped by its author rather than a short heading.
const HARD_WRAPPED: usize = 50;

/// `text` with hard-wrapped prose joined into one line per paragraph, so it wraps to the
/// width it is shown at, and a first line that only repeats `title` dropped with the blank
/// after it. Blank lines, indented lines, list items and lines after a short one keep their
/// own row.
pub fn reflow(text: &str, title: &str) -> String {
    let mut lines = text.lines().peekable();
    let heading = |first: &str| !first.trim().is_empty() && title.starts_with(first.trim());
    if lines.peek().is_some_and(|first| heading(first)) {
        lines.next();
        if lines.peek().is_some_and(|l| l.trim().is_empty()) {
            lines.next();
        }
    }
    // Rules, copyright lines and list items stand alone; only words on both sides join.
    let rule = |line: &str| !line.chars().any(char::is_alphanumeric);
    let starts_block = |line: &str| {
        rule(line)
            || line.starts_with(char::is_whitespace)
            || line.starts_with("Copyright")
            || line.starts_with('©')
            || line.starts_with(['-', '*', '•'])
            || line
                .split_once(". ")
                .is_some_and(|(n, _)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
    };
    let mut out: Vec<String> = Vec::new();
    let mut joinable = false;
    for line in lines {
        let blank = line.trim().is_empty();
        match out.last_mut() {
            Some(last) if joinable && !blank && !starts_block(line) => {
                last.push(' ');
                last.push_str(line.trim_end());
            }
            _ => out.push(line.trim_end().to_owned()),
        }
        let last = out.last().map(String::as_str).unwrap_or_default();
        joinable = !blank
            && !rule(line)
            && !last.starts_with(char::is_whitespace)
            && line.chars().count() >= HARD_WRAPPED;
    }
    out.join("\n")
}

/// Splits `text` into rows no wider than `width`, with `advance` giving each character's width.
/// Every source line starts a row. A wider line breaks at its spaces, losing its indent and runs
/// of spaces, and a word wider than a row is cut, keeping at least one character per row.
pub fn wrap_lines(text: &str, width: f32, mut advance: impl FnMut(char) -> f32) -> Vec<String> {
    let mut measure = |s: &str| s.chars().map(&mut advance).sum::<f32>();
    let space = measure(" ");
    let mut out = Vec::new();
    for line in text.lines() {
        if measure(line) <= width {
            out.push(line.to_owned());
            continue;
        }
        let (mut row, mut used) = (String::new(), 0.);
        for mut word in line.split_whitespace() {
            loop {
                let wide = measure(word);
                let gap = if row.is_empty() { 0. } else { space };
                if used + gap + wide <= width {
                    if !row.is_empty() {
                        row.push(' ');
                    }
                    row.push_str(word);
                    used += gap + wide;
                    break;
                }
                if !row.is_empty() {
                    out.push(std::mem::take(&mut row));
                    used = 0.;
                    continue;
                }
                let mut taken = 0.;
                let cut = (word.char_indices())
                    .find(|&(i, c)| {
                        taken += measure(&word[i..i + c.len_utf8()]);
                        i > 0 && taken > width
                    })
                    .map_or(word.len(), |(i, _)| i);
                out.push(word[..cut].to_owned());
                word = &word[cut..];
                if word.is_empty() {
                    break;
                }
            }
        }
        if !row.is_empty() {
            out.push(row);
        }
    }
    out
}

/// Every embedded notice, ordered by file name with the third-party crate notices last.
pub fn all() -> Vec<Notice> {
    let mut files: Vec<String> = Licences::iter().map(|f| f.into_owned()).collect();
    files.sort_by(|a, b| (a == THIRD_PARTY, a).cmp(&(b == THIRD_PARTY, b)));
    files
        .into_iter()
        .filter_map(|file| {
            let bytes = Licences::get(&file)?.data;
            Some(Notice {
                title: title_for(&file),
                text: String::from_utf8_lossy(&bytes).into_owned(),
                file,
            })
        })
        .collect()
}

/// The plain title for a notice file: a known one's title, else the file stem with dashes as spaces.
pub fn title_for(file: &str) -> String {
    if let Some((_, title)) = TITLES.iter().find(|(known, _)| *known == file) {
        return (*title).to_owned();
    }
    let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
    stem.replace('-', " ")
}
