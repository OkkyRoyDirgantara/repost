//! Parser for `text/event-stream`, as the HTML standard describes it.
//! There is no automatic reconnect: the user sends requests, not the application.

use bytes::BytesMut;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SseEvent {
    /// Empty means `message`.
    pub event: String,
    pub data: String,
    pub id: Option<String>,
    pub retry: Option<u64>,
}

#[derive(Default)]
pub struct SseParser {
    buf: BytesMut,
    started: bool,
    /// The last byte was a CR, so a LF that follows belongs to the same line end.
    after_cr: bool,
    event: String,
    data: Option<String>,
    last_id: Option<String>,
    retry: Option<u64>,
}

/// One event cannot use more memory than this.
const MAX_EVENT: usize = 16 * 1024 * 1024;

impl SseParser {
    /// Returns the events that are complete. An event without data is not returned.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<SseEvent> {
        self.buf.extend_from_slice(chunk);
        if !self.started {
            const BOM: &[u8] = b"\xEF\xBB\xBF";
            if self.buf.len() < BOM.len() && BOM.starts_with(&self.buf) {
                return Vec::new();
            }
            if self.buf.starts_with(BOM) {
                let _ = self.buf.split_to(BOM.len());
            }
            self.started = true;
        }
        let mut events = Vec::new();
        loop {
            if self.after_cr && self.buf.first() == Some(&b'\n') {
                let _ = self.buf.split_to(1);
            }
            if !self.buf.is_empty() {
                self.after_cr = false;
            }
            let Some(end) = self.buf.iter().position(|b| matches!(b, b'\r' | b'\n')) else {
                if self.buf.len() > MAX_EVENT {
                    self.buf.clear();
                }
                return events;
            };
            let line = self.buf.split_to(end + 1);
            self.after_cr = line[end] == b'\r';
            let line = String::from_utf8_lossy(&line[..end]).into_owned();
            if line.is_empty() {
                events.extend(self.dispatch());
            } else {
                self.field(&line);
            }
        }
    }

    fn dispatch(&mut self) -> Option<SseEvent> {
        let event = std::mem::take(&mut self.event);
        let retry = self.retry.take();
        let mut data = self.data.take()?;
        data.pop();
        Some(SseEvent {
            event,
            data,
            id: self.last_id.clone(),
            retry,
        })
    }

    fn field(&mut self, line: &str) {
        let (name, value) = line.split_once(':').unwrap_or((line, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match name {
            "event" => self.event = value.to_string(),
            "data" => {
                let data = self.data.get_or_insert_with(String::new);
                if data.len() + value.len() <= MAX_EVENT {
                    data.push_str(value);
                    data.push('\n');
                }
            }
            "id" if !value.contains('\0') => self.last_id = Some(value.to_string()),
            "retry" if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) => {
                self.retry = value.parse().ok();
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_in_all_splits() {
        let text = "\u{feff}: comment\r\nevent: add\r\ndata: 1\r\ndata:2\r\nid: 7\r\n\r\n\
                    data\n\nretry: 10\rdata: é\r\revent: none\n\ndata: cut";
        for step in 1..text.len() {
            let mut parser = SseParser::default();
            let events: Vec<_> = text
                .as_bytes()
                .chunks(step)
                .flat_map(|c| parser.push(c))
                .collect();
            let expected = [("add", "1\n2", None), ("", "", None), ("", "é", Some(10))];
            assert_eq!(events.len(), 3, "step {step}: {events:?}");
            for (event, (name, data, retry)) in events.iter().zip(expected) {
                assert_eq!((event.event.as_str(), event.data.as_str()), (name, data));
                assert_eq!((event.id.as_deref(), event.retry), (Some("7"), retry));
            }
        }
    }
}
