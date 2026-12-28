//! Análisis de enlaces e identificadores de Google Drive.

use url::Url;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveRef {
    pub id: String,
    pub resource_key: Option<String>,
    pub is_folder_hint: bool,
}

/// Interpreta una URL compartida de Drive o un identificador crudo.
pub fn parse_drive_ref(input: &str) -> Option<DriveRef> {
    let raw = input.trim();
    if raw.is_empty() {
        return None;
    }
    if looks_like_raw_id(raw) {
        return Some(DriveRef {
            id: raw.to_string(),
            resource_key: None,
            is_folder_hint: false,
        });
    }

    let candidate = if raw.starts_with("http://") || raw.starts_with("https://") {
        raw.to_string()
    } else if raw.contains("drive.google.com") || raw.contains("docs.google.com") {
        format!("https://{raw}")
    } else {
        return None;
    };

    let url = Url::parse(&candidate).ok()?;
    let resource_key = url
        .query_pairs()
        .find(|(k, _)| k == "resourcekey")
        .map(|(_, v)| v.to_string())
        .filter(|v| !v.is_empty());

    if let Some(id) = url
        .query_pairs()
        .find(|(k, _)| k == "id")
        .map(|(_, v)| v.to_string())
        .filter(|v| looks_like_raw_id(v))
    {
        let folder_hint = url.path().contains("/folders/") || url.path().contains("folderview");
        return Some(DriveRef {
            id,
            resource_key,
            is_folder_hint: folder_hint,
        });
    }

    let segments: Vec<&str> = url.path().split('/').filter(|s| !s.is_empty()).collect();
    for (i, seg) in segments.iter().enumerate() {
        if *seg == "folders" {
            if let Some(id) = segments.get(i + 1).copied().filter(|id| looks_like_raw_id(id)) {
                return Some(DriveRef {
                    id: id.to_string(),
                    resource_key,
                    is_folder_hint: true,
                });
            }
        }
        if *seg == "d" {
            if let Some(id) = segments.get(i + 1).copied().filter(|id| looks_like_raw_id(id)) {
                return Some(DriveRef {
                    id: id.to_string(),
                    resource_key,
                    is_folder_hint: false,
                });
            }
        }
    }
    None
}

pub fn looks_like_raw_id(value: &str) -> bool {
    let value = value.trim();
    if value.len() < 10 || value.len() > 128 {
        return false;
    }
    value
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parsea_urls_y_ids() {
        let folder = parse_drive_ref(
            "https://drive.google.com/drive/folders/1A2B3C4D5E6F7G8H9I0J?resourcekey=0-abc",
        )
        .unwrap();
        assert_eq!(folder.id, "1A2B3C4D5E6F7G8H9I0J");
        assert_eq!(folder.resource_key.as_deref(), Some("0-abc"));
        assert!(folder.is_folder_hint);

        let u0 = parse_drive_ref("https://drive.google.com/drive/u/0/folders/1A2B3C4D5E6F7G8H9I0J")
            .unwrap();
        assert_eq!(u0.id, "1A2B3C4D5E6F7G8H9I0J");
        assert!(u0.is_folder_hint);

        let open = parse_drive_ref("https://drive.google.com/open?id=1A2B3C4D5E6F7G8H9I0J&resourcekey=rk1")
            .unwrap();
        assert_eq!(open.id, "1A2B3C4D5E6F7G8H9I0J");
        assert_eq!(open.resource_key.as_deref(), Some("rk1"));

        let file = parse_drive_ref("https://drive.google.com/file/d/1A2B3C4D5E6F7G8H9I0J/view").unwrap();
        assert_eq!(file.id, "1A2B3C4D5E6F7G8H9I0J");
        assert!(!file.is_folder_hint);

        let raw = parse_drive_ref("1A2B3C4D5E6F7G8H9I0J").unwrap();
        assert_eq!(raw.id, "1A2B3C4D5E6F7G8H9I0J");

        assert!(parse_drive_ref("no es un enlace").is_none());
        assert!(parse_drive_ref("").is_none());
    }
}
