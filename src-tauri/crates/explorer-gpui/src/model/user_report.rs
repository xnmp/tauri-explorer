//! The Report Issue draft (`state/user-report-draft.svelte.ts`): its text
//! (persisted between launches), its in-session attachments, and the
//! attach and submit state machines. It is the only owner of all of it: the
//! dialog reads its fields from here and calls into it (#893).
//!
//! A submission snapshots the draft and its revision; only that submission
//! may settle the pending state, and a success clears the draft only if
//! nothing changed since it was sent, so a newer unsent draft survives the
//! older report completing. A clear invalidates every attachment read in
//! flight by bumping a generation.

use std::path::{Path, PathBuf};

use crate::domain::user_report::{self, Kind, Usage};

/// The persisted text of the draft (`UserReportTextDraft`).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct TextDraft {
    pub kind: Kind,
    pub title: String,
    pub body: String,
    pub contact: String,
}

/// An attachment in the draft (`UserReportAttachment`), with its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    pub name: String,
    pub media_type: &'static str,
    pub bytes: Vec<u8>,
}

impl Attachment {
    pub fn is_video(&self) -> bool {
        self.media_type.starts_with("video/")
    }
}

/// A submission in flight: what was sent and the draft revision it saw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Submission {
    pub draft: TextDraft,
    pub attachments: Vec<Attachment>,
    revision: u64,
    id: u64,
}

/// Files read from disk: name, media type, bytes.
pub type ReadFiles = Vec<(String, &'static str, Vec<u8>)>;

/// A read of picked files in flight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadToken {
    generation: u64,
}

/// The draft store.
#[derive(Debug, Default)]
pub struct Drafts {
    text: TextDraft,
    attachments: Vec<Attachment>,
    revision: u64,
    generation: u64,
    reads: usize,
    pending: Option<Submission>,
    next_submission: u64,
    /// The text changed since it was last written.
    dirty: bool,
    /// Clipboard reads in flight (`activeReads.clipboard`).
    clipboard_reads: usize,
    /// The bytes the last clipboard attach added (`clipboardAttachmentData`):
    /// while they are attached, the dialog offers no second clipboard attach.
    clipboard_data: Option<Vec<u8>>,
}

impl Drafts {
    /// The store, with the text persisted at `file` (if readable).
    pub fn load(file: Option<&Path>) -> Self {
        let text = file
            .and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|s| serde_json::from_str::<TextDraft>(&s).ok())
            .unwrap_or_default();
        Self {
            text,
            ..Default::default()
        }
    }

    pub fn text(&self) -> &TextDraft {
        &self.text
    }

    pub fn attachments(&self) -> &[Attachment] {
        &self.attachments
    }

    pub fn submitting(&self) -> bool {
        self.pending.is_some()
    }

    pub fn reading(&self) -> bool {
        self.reads > 0
    }

    /// Changes the text; returns whether anything changed.
    pub fn update(&mut self, change: impl FnOnce(&mut TextDraft)) -> bool {
        let mut next = self.text.clone();
        change(&mut next);
        next.title = user_report::clip_units(&next.title, user_report::MAX_TITLE_UNITS);
        next.body = user_report::clip_units(&next.body, user_report::MAX_DESCRIPTION_UNITS);
        next.contact = user_report::clip_units(&next.contact, user_report::MAX_CONTACT_UNITS);
        if next == self.text {
            return false;
        }
        self.text = next;
        self.revision += 1;
        self.dirty = true;
        true
    }

    pub fn usage(&self) -> Usage {
        Usage {
            count: self.attachments.len(),
            bytes: self.attachments.iter().map(|a| a.bytes.len()).sum(),
        }
    }

    /// Starts reading picked files: refused while a report is being sent.
    pub fn begin_read(&mut self) -> Option<ReadToken> {
        if self.pending.is_some() {
            return None;
        }
        self.reads += 1;
        Some(ReadToken {
            generation: self.generation,
        })
    }

    /// A read finished with `read` (name, media type, bytes): admitted
    /// against the attachments as they are now, so overlapping reads cannot
    /// pass the limits together. Returns the error to show, if any. A read
    /// that a clear made stale changes nothing.
    pub fn finish_read(
        &mut self,
        token: ReadToken,
        read: Result<ReadFiles, String>,
    ) -> Option<String> {
        if token.generation != self.generation {
            return None;
        }
        self.reads = self.reads.saturating_sub(1);
        let read = match read {
            Ok(read) => read,
            Err(e) => return Some(e),
        };
        if let Some(error) = user_report::validate_read(&read, self.usage()) {
            return Some(error);
        }
        self.attachments.extend(
            read.into_iter()
                .map(|(name, media_type, bytes)| Attachment {
                    name,
                    media_type,
                    bytes,
                }),
        );
        self.revision += 1;
        None
    }

    /// Starts reading the clipboard: refused while a report is being sent.
    pub fn begin_clipboard_read(&mut self) -> Option<ReadToken> {
        let token = self.begin_read()?;
        self.clipboard_reads += 1;
        Some(token)
    }

    /// A clipboard read finished (`attachClipboard`): admitted against the
    /// attachments as they are now. Returns the error to show, if any; a
    /// read a clear made stale changes nothing.
    pub fn finish_clipboard_read(
        &mut self,
        token: ReadToken,
        read: Result<(String, &'static str, Vec<u8>), String>,
    ) -> Option<String> {
        if token.generation != self.generation {
            return None;
        }
        self.clipboard_reads = self.clipboard_reads.saturating_sub(1);
        let bytes = read.as_ref().ok().map(|(_, _, b)| b.clone());
        let error = self.finish_read(token, read.map(|one| vec![one]));
        if error.is_none() {
            self.clipboard_data = bytes;
        }
        error
    }

    pub fn reading_clipboard(&self) -> bool {
        self.clipboard_reads > 0
    }

    /// The last clipboard attachment is still in the draft.
    pub fn clipboard_attached(&self) -> bool {
        self.clipboard_data
            .as_ref()
            .is_some_and(|data| self.attachments.iter().any(|a| &a.bytes == data))
    }

    pub fn remove_attachment(&mut self, index: usize) {
        if index < self.attachments.len() {
            self.attachments.remove(index);
            self.revision += 1;
        }
    }

    /// Takes the draft for sending, unless one is already in flight or
    /// attachments are still being read.
    pub fn begin_submission(&mut self) -> Option<Submission> {
        if self.pending.is_some() || self.reads > 0 {
            return None;
        }
        self.next_submission += 1;
        let submission = Submission {
            draft: self.text.clone(),
            attachments: self.attachments.clone(),
            revision: self.revision,
            id: self.next_submission,
        };
        self.pending = Some(submission.clone());
        self.dirty = true;
        Some(submission)
    }

    /// Settles `submission`; only it may. An accepted one clears the draft
    /// if it is unchanged since; returns whether it did.
    pub fn finish_submission(&mut self, submission: &Submission, accepted: bool) -> bool {
        if self.pending.as_ref().map(|p| p.id) != Some(submission.id) {
            return false;
        }
        self.pending = None;
        let clear = accepted && self.revision == submission.revision;
        if clear {
            self.clear();
        }
        self.dirty = true;
        clear
    }

    /// Empties the draft and invalidates reads in flight.
    pub fn clear(&mut self) {
        self.text = TextDraft::default();
        self.attachments.clear();
        self.generation += 1;
        self.reads = 0;
        self.clipboard_reads = 0;
        self.clipboard_data = None;
        self.revision += 1;
        self.dirty = true;
    }

    /// The text to write if it changed since the last write.
    pub fn take_unsaved(&mut self) -> Option<String> {
        if !std::mem::take(&mut self.dirty) {
            return None;
        }
        serde_json::to_string(&self.text).ok()
    }
}

/// Writes a draft's JSON to `file` (temp file and rename, so a crash
/// mid-write never leaves half a draft).
pub fn write(file: &Path, json: &str) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp: PathBuf = file.with_extension("json.tmp");
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, file)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n0000";

    fn png(name: &str) -> (String, &'static str, Vec<u8>) {
        (name.into(), "image/png", PNG.to_vec())
    }

    #[test]
    fn a_pending_report_cannot_be_sent_twice_and_success_clears_only_its_text() {
        let mut d = Drafts::default();
        d.update(|t| t.title = "One pending report".into());
        let sent = d.begin_submission().unwrap();
        assert!(d.begin_submission().is_none(), "no second send");
        assert!(d.finish_submission(&sent, true));
        assert_eq!(d.text(), &TextDraft::default());
    }

    #[test]
    fn a_newer_draft_survives_the_older_report_completing() {
        let mut d = Drafts::default();
        d.update(|t| t.title = "First".into());
        let sent = d.begin_submission().unwrap();
        d.update(|t| t.title = "New unsent draft".into());
        assert!(!d.finish_submission(&sent, true));
        assert_eq!(d.text().title, "New unsent draft");
        assert!(!d.submitting());
    }

    #[test]
    fn a_failed_report_keeps_text_and_attachments() {
        let mut d = Drafts::default();
        d.update(|t| t.title = "Keep".into());
        let token = d.begin_read().unwrap();
        assert_eq!(d.finish_read(token, Ok(vec![png("a.png")])), None);
        let sent = d.begin_submission().unwrap();
        assert_eq!(sent.attachments.len(), 1);
        assert!(!d.finish_submission(&sent, false));
        assert_eq!(d.text().title, "Keep");
        assert_eq!(d.attachments().len(), 1);
    }

    #[test]
    fn overlapping_reads_are_admitted_against_the_latest_selection() {
        let mut d = Drafts::default();
        let one = d.begin_read().unwrap();
        let two = d.begin_read().unwrap();
        assert!(d.reading());
        assert!(d.begin_submission().is_none(), "Submit waits for reads");
        assert_eq!(
            d.finish_read(one, Ok(vec![png("1.png"), png("2.png")])),
            None
        );
        let err = d
            .finish_read(two, Ok(vec![png("3.png"), png("4.png")]))
            .unwrap();
        assert!(err.contains("up to 3"), "{err}");
        assert_eq!(d.attachments().len(), 2);
        assert!(!d.reading());
    }

    #[test]
    fn a_clear_makes_reads_in_flight_stale() {
        let mut d = Drafts::default();
        let token = d.begin_read().unwrap();
        d.clear();
        assert_eq!(d.finish_read(token, Ok(vec![png("late.png")])), None);
        assert!(d.attachments().is_empty());
        assert!(!d.reading());
    }

    #[test]
    fn reads_are_refused_while_sending() {
        let mut d = Drafts::default();
        d.update(|t| t.title = "t".into());
        let _sent = d.begin_submission().unwrap();
        assert!(d.begin_read().is_none());
    }

    #[test]
    fn the_text_round_trips_and_malformed_files_read_as_empty() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("report-draft.json");
        let mut d = Drafts::load(Some(&file));
        d.update(|t| {
            t.title = "Do not lose this title".into();
            t.kind = Kind::Feature;
        });
        write(&file, &d.take_unsaved().unwrap()).unwrap();
        assert!(d.take_unsaved().is_none(), "written");
        let back = Drafts::load(Some(&file));
        assert_eq!(back.text().title, "Do not lose this title");
        assert_eq!(back.text().kind, Kind::Feature);
        std::fs::write(&file, "[1,2]").unwrap();
        assert_eq!(Drafts::load(Some(&file)).text(), &TextDraft::default());
        std::fs::write(&file, r#"{"title":"only"}"#).unwrap();
        assert_eq!(Drafts::load(Some(&file)).text().title, "only");
    }

    #[test]
    fn fields_are_held_to_their_limits() {
        let mut d = Drafts::default();
        d.update(|t| t.title = "x".repeat(500));
        assert_eq!(d.text().title.len(), 120);
        assert!(!d.update(|t| t.title = "x".repeat(500)), "unchanged");
    }

    /// `attachClipboard`: one read at a time is tracked as the clipboard's,
    /// its attachment is remembered while it stays in the draft, a clear
    /// drops a read in flight, and a failed read reports its message.
    #[test]
    fn a_clipboard_read_is_admitted_remembered_and_dropped_by_a_clear() {
        let mut d = Drafts::default();
        let t = d.begin_clipboard_read().unwrap();
        assert!(d.reading_clipboard() && d.reading());
        assert_eq!(
            d.finish_clipboard_read(t, Ok(png("Clipboard screenshot.png"))),
            None
        );
        assert!(!d.reading_clipboard() && !d.reading());
        assert!(d.clipboard_attached());
        d.remove_attachment(0);
        assert!(!d.clipboard_attached(), "removed: offered again");

        let t = d.begin_clipboard_read().unwrap();
        d.clear();
        assert_eq!(d.finish_clipboard_read(t, Ok(png("late.png"))), None);
        assert!(d.attachments().is_empty() && !d.reading_clipboard());

        let t = d.begin_clipboard_read().unwrap();
        assert_eq!(
            d.finish_clipboard_read(t, Err("No image data in clipboard".into()))
                .as_deref(),
            Some("No image data in clipboard")
        );
        assert!(!d.reading_clipboard());
    }
}
