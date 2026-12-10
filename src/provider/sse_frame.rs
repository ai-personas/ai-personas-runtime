//! Bounded UTF-8 Server-Sent Events (SSE) line and frame parser shared across
//! Responses, Messages, and Chat Completions streams.

/// Defensive local ceilings on a single streaming provider response.
/// Far above any valid decision JSON or normal SSE stream, while stopping
/// runaway output or reasoning repetition locally instead of waiting for
/// remote gateway timeouts.
pub(super) const MAX_STREAM_BYTES: usize = 16 * 1024 * 1024;
pub(super) const MAX_FRAME_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SseEvent {
    pub(super) event: Option<String>,
    pub(super) data: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SseFrameError {
    StreamByteCountOverflow,
    StreamLimitExceeded,
    FrameLimitExceeded,
    InvalidUtf8,
    UnsupportedField,
    EventWithoutData,
}

pub(super) struct SseFrameParser {
    line: Vec<u8>,
    data: String,
    event_name: Option<String>,
    saw_data: bool,
    first_line: bool,
    frame_bytes: usize,
    observed_bytes: usize,
    comment_count: u64,
    max_stream_bytes: usize,
    max_frame_bytes: usize,
}

impl SseFrameParser {
    pub(super) fn new() -> Self {
        Self {
            line: Vec::new(),
            data: String::new(),
            event_name: None,
            saw_data: false,
            first_line: true,
            frame_bytes: 0,
            observed_bytes: 0,
            comment_count: 0,
            max_stream_bytes: MAX_STREAM_BYTES,
            max_frame_bytes: MAX_FRAME_BYTES,
        }
    }

    pub(super) fn observed_bytes(&self) -> usize {
        self.observed_bytes
    }

    pub(super) fn comment_count(&self) -> u64 {
        self.comment_count
    }

    pub(super) fn buffered_line_bytes(&self) -> usize {
        self.line.len()
    }

    pub(super) fn buffered_data_bytes(&self) -> usize {
        self.data.len()
    }

    pub(super) fn pending_event_name(&self) -> Option<&str> {
        self.event_name.as_deref()
    }

    pub(super) fn has_pending(&self) -> bool {
        !self.line.is_empty() || self.saw_data || self.event_name.is_some()
    }

    /// Account for an incoming transport chunk before draining frames with `next_event`.
    pub(super) fn observe_chunk(&mut self, len: usize) -> Result<(), SseFrameError> {
        self.observed_bytes = self
            .observed_bytes
            .checked_add(len)
            .ok_or(SseFrameError::StreamByteCountOverflow)?;
        if self.observed_bytes > self.max_stream_bytes {
            return Err(SseFrameError::StreamLimitExceeded);
        }
        Ok(())
    }

    /// Advance through `*remaining` until a blank-line-terminated SSE event is
    /// ready (`Ok(Some(event))`), `*remaining` is exhausted (`Ok(None)`), or a
    /// framing/limit violation occurs (`Err(err)`).
    pub(super) fn next_event(
        &mut self,
        remaining: &mut &[u8],
    ) -> Result<Option<SseEvent>, SseFrameError> {
        while let Some((&byte, rest)) = remaining.split_first() {
            *remaining = rest;
            self.frame_bytes = self.frame_bytes.saturating_add(1);
            if self.frame_bytes > self.max_frame_bytes {
                return Err(SseFrameError::FrameLimitExceeded);
            }
            if byte != b'\n' {
                self.line.push(byte);
                continue;
            }
            let mut line = std::mem::take(&mut self.line);
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            if line.is_empty() {
                if self.saw_data {
                    let event = SseEvent {
                        event: self.event_name.take(),
                        data: std::mem::take(&mut self.data),
                    };
                    self.saw_data = false;
                    self.frame_bytes = 0;
                    return Ok(Some(event));
                }
                if self.event_name.is_some() {
                    return Err(SseFrameError::EventWithoutData);
                }
                self.frame_bytes = 0;
                continue;
            }
            self.parse_field_line(&line)?;
        }
        Ok(None)
    }

    /// Flush any trailing non-empty line and pending frame at EOF.
    /// Streams requiring a terminating blank line before EOF should check
    /// `has_pending()` instead of calling `finish()`.
    pub(super) fn finish(&mut self) -> Result<Option<SseEvent>, SseFrameError> {
        if !self.line.is_empty() {
            let mut line = std::mem::take(&mut self.line);
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            if !line.is_empty() {
                self.parse_field_line(&line)?;
            }
        }
        self.frame_bytes = 0;
        if self.saw_data {
            let event = SseEvent {
                event: self.event_name.take(),
                data: std::mem::take(&mut self.data),
            };
            self.saw_data = false;
            Ok(Some(event))
        } else if self.event_name.is_some() {
            Err(SseFrameError::EventWithoutData)
        } else {
            Ok(None)
        }
    }

    fn parse_field_line(&mut self, raw: &[u8]) -> Result<(), SseFrameError> {
        let mut line = std::str::from_utf8(raw).map_err(|_| SseFrameError::InvalidUtf8)?;
        if self.first_line {
            self.first_line = false;
            line = line.strip_prefix('\u{feff}').unwrap_or(line);
        }
        if line.starts_with(':') {
            self.comment_count = self.comment_count.saturating_add(1);
            if !self.saw_data && self.event_name.is_none() {
                self.frame_bytes = 0;
            }
            return Ok(());
        }
        let (name, value) = line.split_once(':').unwrap_or((line, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match name {
            "data" => {
                if self.saw_data {
                    self.data.push('\n');
                }
                self.data.push_str(value);
                self.saw_data = true;
                Ok(())
            }
            "event" => {
                self.event_name = Some(value.to_owned());
                Ok(())
            }
            // SSE transport IDs and retry hints do not authorize a replay.
            "id" | "retry" => Ok(()),
            _ => Err(SseFrameError::UnsupportedField),
        }
    }
}
