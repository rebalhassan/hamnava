use std::fmt;

use pulldown_cmark::{Event, LinkType, Parser, Tag};
use serde::Serialize;
use zeroize::{Zeroize, Zeroizing};

use super::TtsError;

const MAX_CHARACTERS: usize = 4000;
/// Characters per request of a reply over [`MAX_CHARACTERS`] (about 40 seconds): the next
/// request waits unread while one plays, so it must not wait for minutes.
const PART_CHARACTERS: usize = 600;

/// A validated nonsecret voice identifier that cannot escape one URL path segment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct VoiceId(String);

impl VoiceId {
    /// Validates an explicit voice identifier without network access.
    ///
    /// # Errors
    /// Returns [`TtsError::InvalidVoice`] for empty, over-128-byte or non-ASCII-safe identifiers.
    ///
    /// # Examples
    /// ```
    /// use hamnava_audio::tts::VoiceId;
    /// assert!(VoiceId::parse("voice_1".into()).is_ok());
    /// assert!(VoiceId::parse("../escape".into()).is_err());
    /// ```
    pub fn parse(raw: String) -> Result<Self, TtsError> {
        if raw.is_empty()
            || raw.len() > 128
            || !raw
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        {
            return Err(TtsError::InvalidVoice);
        }
        Ok(Self(raw))
    }

    /// Borrows the validated path identifier.
    ///
    /// # Examples
    /// ```
    /// use hamnava_audio::tts::VoiceId;
    /// let voice = VoiceId::parse("voice_1".into())?;
    /// assert_eq!(voice.as_str(), "voice_1");
    /// # Ok::<(), hamnava_audio::TtsError>(())
    /// ```
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Bounded normalized assistant prose; owned buffers are zeroized on drop.
///
/// Debug is redacted and there is deliberately no Serialize implementation.
/// Only the provider's private two-field wire DTO may expose this text.
pub struct SpokenText(Zeroizing<String>);

impl fmt::Debug for SpokenText {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("SpokenText([REDACTED])")
    }
}

impl SpokenText {
    /// Converts a completed answer into plain speech prose, without rendering HTML.
    ///
    /// Code blocks, image alt text, raw HTML and URLs are excluded; empty results skip speech.
    /// Input and staging buffers are zeroized, but allocator/parser/vendor erasure is not promised.
    ///
    /// # Errors
    /// Returns [`TtsError::TooLong`] when normalized prose exceeds 4000 Unicode scalar values.
    ///
    /// # Examples
    /// ```
    /// use hamnava_audio::tts::SpokenText;
    /// let text = SpokenText::from_reply("Read **Settings**.".into())?;
    /// assert_eq!(text.map(|value| value.expose().to_owned()), Some("Read Settings.".into()));
    /// # Ok::<(), hamnava_audio::TtsError>(())
    /// ```
    pub fn from_reply(text: String) -> Result<Option<Self>, TtsError> {
        Self::normalized(text, MAX_CHARACTERS)
    }

    /// Like [`Self::from_reply`], but a reply too long for one request comes back as several
    /// texts to speak in order, split between sentences.
    ///
    /// # Errors
    /// Returns [`TtsError::TooLong`] when a single word exceeds 4000 characters.
    ///
    /// # Examples
    /// ```
    /// use hamnava_audio::tts::SpokenText;
    /// assert_eq!(SpokenText::parts_from_reply("Short.".into())?.len(), 1);
    /// assert!(SpokenText::parts_from_reply("A sentence. ".repeat(500))?.len() > 1);
    /// # Ok::<(), hamnava_audio::TtsError>(())
    /// ```
    pub fn parts_from_reply(text: String) -> Result<Vec<Self>, TtsError> {
        let Some(whole) = Self::normalized(text, usize::MAX)? else {
            return Ok(Vec::new());
        };
        if whole.0.chars().count() <= MAX_CHARACTERS {
            return Ok(vec![whole]);
        }
        let mut parts = Vec::new();
        let mut rest = whole.0.trim();
        while !rest.is_empty() {
            let (part, after) = rest.split_at(part_end(rest));
            parts.push(Self(Zeroizing::new(part.trim_end().to_owned())));
            rest = after.trim_start();
        }
        Ok(parts)
    }

    fn normalized(text: String, limit: usize) -> Result<Option<Self>, TtsError> {
        let input = Zeroizing::new(text);
        let mut builder = SpeechBuilder {
            limit,
            ..SpeechBuilder::default()
        };
        let mut excluded_depth = 0_usize;
        for event in Parser::new(&input) {
            if excluded_depth != 0 {
                match event {
                    Event::Start(_) => excluded_depth = excluded_depth.saturating_add(1),
                    Event::End(_) => excluded_depth = excluded_depth.saturating_sub(1),
                    _ => {}
                }
                continue;
            }
            match event {
                Event::Start(tag) if excluded(&tag) => excluded_depth = 1,
                Event::Text(value) | Event::Code(value) => builder.extend(&value)?,
                Event::Start(Tag::Paragraph | Tag::Heading { .. } | Tag::Item)
                | Event::End(
                    pulldown_cmark::TagEnd::Paragraph
                    | pulldown_cmark::TagEnd::Heading(_)
                    | pulldown_cmark::TagEnd::Item,
                )
                | Event::SoftBreak
                | Event::HardBreak
                | Event::Rule => builder.boundary()?,
                _ => {}
            }
        }
        builder.boundary()?;
        Ok((!builder.output.is_empty()).then_some(Self(builder.output)))
    }

    /// Produces the fixed backend-owned Preview phrase, never conversation content.
    ///
    /// # Examples
    /// ```
    /// use hamnava_audio::tts::SpokenText;
    /// assert_eq!(SpokenText::preview().expose(), "Hello, I'm Hamnava. This is my voice.");
    /// ```
    #[must_use]
    pub fn preview() -> Self {
        Self(Zeroizing::new(
            "Hello, I'm Hamnava. This is my voice.".to_owned(),
        ))
    }

    /// Explicitly borrows prose for the private provider request serializer.
    ///
    /// # Examples
    /// ```
    /// use hamnava_audio::tts::SpokenText;
    /// assert!(SpokenText::preview().expose().starts_with("Hello"));
    /// ```
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

const fn excluded(tag: &Tag<'_>) -> bool {
    matches!(
        tag,
        Tag::CodeBlock(_)
            | Tag::Image { .. }
            | Tag::HtmlBlock
            | Tag::Link {
                link_type: LinkType::Autolink | LinkType::Email,
                ..
            }
    )
}

/// Where the first part of `text` ends: after its last whole sentence that fits, else after
/// its last word that fits, else at the limit. Never zero for nonempty text.
fn part_end(text: &str) -> usize {
    let Some((limit, _)) = text.char_indices().nth(PART_CHARACTERS) else {
        return text.len();
    };
    let (mut sentence, mut word, mut previous) = (None, None, ' ');
    for (at, character) in text.char_indices().take_while(|(at, _)| *at <= limit) {
        if character == ' ' && at > 0 {
            word = Some(at);
            if matches!(previous, '.' | '!' | '?' | '…' | ':' | ';') {
                sentence = Some(at);
            }
        }
        if matches!(previous, '。' | '！' | '？') {
            sentence = Some(at);
        }
        previous = character;
    }
    sentence.or(word).unwrap_or(limit)
}

#[derive(Default)]
struct SpeechBuilder {
    /// Most characters `output` may hold.
    limit: usize,
    output: Zeroizing<String>,
    word: Zeroizing<String>,
    output_characters: usize,
    word_characters: usize,
    space: bool,
    dropping_url: bool,
}

impl SpeechBuilder {
    fn extend(&mut self, value: &str) -> Result<(), TtsError> {
        for character in value.chars() {
            if character.is_whitespace() {
                self.boundary()?;
            } else if !self.dropping_url {
                if self.word_characters >= MAX_CHARACTERS {
                    return Err(TtsError::TooLong);
                }
                self.word.push(match character {
                    '<' => '‹',
                    '>' => '›',
                    other => other,
                });
                self.word_characters = self.word_characters.saturating_add(1);
                if is_url(&self.word) {
                    self.word.zeroize();
                    self.word_characters = 0;
                    self.dropping_url = true;
                }
            }
        }
        Ok(())
    }

    fn boundary(&mut self) -> Result<(), TtsError> {
        if !self.word.is_empty() {
            if self.space && !self.output.is_empty() {
                self.append(' ')?;
            }
            // The word may span parser Text/Code fragments (including decoded entities).
            // Iterate it without moving or cloning sensitive staging storage.
            let mut word = std::mem::take(&mut self.word);
            for character in word.chars() {
                self.append(character)?;
            }
            word.zeroize();
            self.word_characters = 0;
        }
        self.dropping_url = false;
        self.space = true;
        Ok(())
    }

    fn append(&mut self, character: char) -> Result<(), TtsError> {
        if self.output_characters >= self.limit {
            return Err(TtsError::TooLong);
        }
        self.output.push(character);
        self.output_characters = self.output_characters.saturating_add(1);
        Ok(())
    }
}

fn is_url(word: &str) -> bool {
    let candidate = word.trim_start_matches(['(', '[', '{', '"', '\'', '‹']);
    let scheme = candidate.split_once(':').map(|(scheme, _)| scheme);
    if !scheme.is_some_and(|scheme| {
        ["http", "https", "ftp", "mailto"]
            .iter()
            .any(|known| scheme.eq_ignore_ascii_case(known))
    }) {
        return false;
    }
    url::Url::parse(candidate).is_ok()
}
