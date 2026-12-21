//! Keep the BOM as the buffer's hidden first character, including for UTF-16.
use super::Issue;
use chardetng::{EncodingDetector, Iso2022JpDetection, Utf8Detection};
use encoding_rs::{Encoding, GB18030, GBK, UTF_8, UTF_16BE, UTF_16LE};
use std::borrow::Cow;

pub(super) fn decode(bytes: Vec<u8>) -> Result<(String, &'static Encoding), Issue> {
    if let Some((codec, _)) = Encoding::for_bom(&bytes) {
        let text = codec
            .decode_without_bom_handling_and_without_replacement(&bytes)
            .ok_or(Issue::Unsupported)?;
        return Ok((text.into_owned(), codec));
    }
    if bytes.contains(&0) {
        return Err(Issue::Unsupported);
    }
    let bytes = match String::from_utf8(bytes) {
        Ok(text) => return Ok((text, UTF_8)),
        Err(error) => error.into_bytes(),
    };
    if bytes.len() < 2 {
        return Err(Issue::Unsupported);
    }
    let mut detector = EncodingDetector::new(Iso2022JpDetection::Deny);
    detector.feed(&bytes, true);
    let guessed = detector.guess(None, Utf8Detection::Deny);
    // GBK decoders can accept GB18030 sequences the GBK encoder cannot write.
    // Require a byte-exact round trip before using the text as a save baseline.
    for codec in [Some(guessed), (guessed == GBK).then_some(GB18030)]
        .into_iter()
        .flatten()
    {
        if let Some(text) = codec.decode_without_bom_handling_and_without_replacement(&bytes) {
            let (encoded, _, errors) = codec.encode(&text);
            if !errors && encoded.as_ref() == bytes {
                return Ok((text.into_owned(), codec));
            }
        }
    }
    Err(Issue::Unsupported)
}

pub(super) fn encode<'a>(codec: &'static Encoding, text: &'a str) -> Result<Cow<'a, [u8]>, Issue> {
    if codec == UTF_8 {
        return Ok(Cow::Borrowed(text.as_bytes()));
    }
    if codec == UTF_16BE || codec == UTF_16LE {
        let order = if codec == UTF_16BE {
            u16::to_be_bytes
        } else {
            u16::to_le_bytes
        };
        return Ok(Cow::Owned(text.encode_utf16().flat_map(order).collect()));
    }
    let (bytes, _, errors) = codec.encode(text);
    // An encoder can report success for a lossy alias, e.g. Shift_JIS yen.
    if errors
        || codec
            .decode_without_bom_handling_and_without_replacement(&bytes)
            .as_deref()
            != Some(text)
    {
        return Err(Issue::Encoding);
    }
    Ok(bytes)
}
