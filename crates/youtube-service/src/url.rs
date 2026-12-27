use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::Url;

const VIDEO_ID_LEN: usize = 11;

/// A validated YouTube URL and the extracted video id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct YoutubeUrl {
    pub original: String,
    pub video_id: String,
    pub canonical_url: String,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum YoutubeUrlError {
    #[error("URL is empty")]
    Empty,

    #[error("URL is not valid: {0}")]
    InvalidUrl(String),

    #[error("URL is not a YouTube link")]
    NotYoutube,

    #[error("YouTube URL is missing a video id")]
    MissingVideoId,

    #[error("YouTube video id is invalid")]
    InvalidVideoId,
}

/// Parse and validate a YouTube watch, share, embed, shorts, or live URL.
pub fn parse_youtube_url(input: &str) -> Result<YoutubeUrl, YoutubeUrlError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(YoutubeUrlError::Empty);
    }

    let parsed = Url::parse(trimmed).map_err(|err| YoutubeUrlError::InvalidUrl(err.to_string()))?;
    if parsed.scheme() != "https" && parsed.scheme() != "http" {
        return Err(YoutubeUrlError::InvalidUrl(
            "only http and https URLs are supported".into(),
        ));
    }

    let host = parsed
        .host_str()
        .ok_or(YoutubeUrlError::NotYoutube)?
        .trim_start_matches("www.")
        .to_ascii_lowercase();

    let video_id = match host.as_str() {
        "youtu.be" => first_path_segment(&parsed).ok_or(YoutubeUrlError::MissingVideoId)?,
        "youtube.com" | "m.youtube.com" | "music.youtube.com" | "youtube-nocookie.com" => {
            extract_youtube_com_id(&parsed)?
        }
        _ => return Err(YoutubeUrlError::NotYoutube),
    };

    if !is_valid_video_id(&video_id) {
        return Err(YoutubeUrlError::InvalidVideoId);
    }

    Ok(YoutubeUrl {
        original: trimmed.to_string(),
        canonical_url: format!("https://www.youtube.com/watch?v={video_id}"),
        video_id,
    })
}

fn extract_youtube_com_id(parsed: &Url) -> Result<String, YoutubeUrlError> {
    if let Some(id) = parsed
        .query_pairs()
        .find(|(key, _)| key == "v")
        .map(|(_, value)| value.into_owned())
    {
        if !id.is_empty() {
            return Ok(id);
        }
    }

    let mut segments = parsed
        .path_segments()
        .map(|segments| segments.filter(|part| !part.is_empty()));

    match segments.as_mut().and_then(|parts| parts.next()) {
        Some("embed") | Some("shorts") | Some("live") | Some("v") => segments
            .and_then(|mut parts| parts.next())
            .map(ToOwned::to_owned)
            .ok_or(YoutubeUrlError::MissingVideoId),
        Some(_) | None => Err(YoutubeUrlError::MissingVideoId),
    }
}

fn first_path_segment(parsed: &Url) -> Option<String> {
    parsed
        .path_segments()?
        .find(|part| !part.is_empty())
        .map(ToOwned::to_owned)
}

fn is_valid_video_id(id: &str) -> bool {
    id.len() == VIDEO_ID_LEN
        && id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_watch_urls() {
        let parsed =
            parse_youtube_url("https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=12s").unwrap();
        assert_eq!(parsed.video_id, "dQw4w9WgXcQ");
        assert_eq!(
            parsed.canonical_url,
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ"
        );
    }

    #[test]
    fn parses_share_embed_shorts_and_music_urls() {
        let cases = [
            "https://youtu.be/dQw4w9WgXcQ",
            "https://www.youtube.com/embed/dQw4w9WgXcQ",
            "https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ",
            "https://www.youtube.com/shorts/dQw4w9WgXcQ",
            "https://youtu.be/dQw4w9WgXcQ?t=12",
            "https://www.youtube.com/live/dQw4w9WgXcQ",
            "https://music.youtube.com/watch?v=dQw4w9WgXcQ",
            "https://m.youtube.com/watch?v=dQw4w9WgXcQ",
            "http://youtube.com/watch?v=dQw4w9WgXcQ",
        ];

        for case in cases {
            let parsed = parse_youtube_url(case).unwrap_or_else(|err| {
                panic!("expected {case} to parse, got {err}");
            });
            assert_eq!(parsed.video_id, "dQw4w9WgXcQ", "{case}");
        }
    }

    #[test]
    fn rejects_invalid_urls() {
        assert_eq!(parse_youtube_url(""), Err(YoutubeUrlError::Empty));
        assert_eq!(parse_youtube_url("   "), Err(YoutubeUrlError::Empty));
        assert!(matches!(
            parse_youtube_url("not a url"),
            Err(YoutubeUrlError::InvalidUrl(_))
        ));
        assert_eq!(
            parse_youtube_url("https://example.com/watch?v=dQw4w9WgXcQ"),
            Err(YoutubeUrlError::NotYoutube)
        );
        assert_eq!(
            parse_youtube_url("https://www.youtube.com/"),
            Err(YoutubeUrlError::MissingVideoId)
        );
        assert_eq!(
            parse_youtube_url("https://www.youtube.com/watch?v=short"),
            Err(YoutubeUrlError::InvalidVideoId)
        );
        assert_eq!(
            parse_youtube_url("javascript:alert(1)"),
            Err(YoutubeUrlError::InvalidUrl(
                "only http and https URLs are supported".into()
            ))
        );
    }
}
