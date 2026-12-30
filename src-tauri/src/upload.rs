//! Gets an image from this computer to where Google Docs can take it from.
//!
//! Google Docs inserts images only from an address. An image inside a doc has
//! one, so the image goes up in a Word file that Drive turns into a doc. That
//! doc is private like any other, and deleted once the image is where it belongs.

use crate::auth::Auth;
use reqwest::header::{CONTENT_TYPE, LOCATION};
use serde_json::{json, Value};
use std::time::Duration;

const START: &str = "https://www.googleapis.com/upload/drive/v3/files?uploadType=resumable&fields=id";
const WORD: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";
const MOST: usize = 40 * 1024 * 1024;

/// Returns the id of the temporary doc.
pub async fn upload(auth: &Auth, image: &[u8], size: (u32, u32)) -> Result<String, String> {
    if image.len() > MOST {
        return Err("This image is too large for Google Docs.".into());
    }
    let word = word_file(image, size)?;
    let token = auth.access_token(false).await?;
    let http = reqwest::Client::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(120))
        .build()
        .map_err(|e| e.to_string())?;
    let lost = |e: reqwest::Error| format!("The image could not be uploaded: {}", e.without_url());
    let about = json!({
        "name": "Graphlo image (temporary)",
        "mimeType": "application/vnd.google-apps.document",
        "appProperties": { "graphlo": "temporary" },
    });
    let start = http.post(START).bearer_auth(&token).header("X-Upload-Content-Type", WORD).json(&about);
    let start = accepted(start.send().await.map_err(lost)?).await?;
    let to = start.headers().get(LOCATION).and_then(|l| l.to_str().ok()).ok_or("Google did not say where to upload.")?;
    let to = url::Url::parse(to).map_err(|e| e.to_string())?;
    if to.domain().is_none_or(|d| !d.ends_with(".googleapis.com")) {
        return Err("Google sent the upload somewhere unexpected.".into());
    }
    let sent = http.put(to).bearer_auth(&token).header(CONTENT_TYPE, WORD).body(word).send().await.map_err(lost)?;
    let made: Value = accepted(sent).await?.json().await.map_err(lost)?;
    made["id"].as_str().map(Into::into).ok_or("Google did not say what it made of the image.".into())
}

async fn accepted(r: reqwest::Response) -> Result<reqwest::Response, String> {
    if r.status().is_success() {
        return Ok(r);
    }
    let status = r.status();
    let v: Value = r.json().await.unwrap_or_default();
    let why = v["error"]["message"].as_str().map_or(status.to_string(), Into::into);
    Err(format!("Google did not take the image: {why}"))
}

fn kind(image: &[u8]) -> Result<(&'static str, &'static str), String> {
    match image {
        [0x89, b'P', b'N', b'G', ..] => Ok(("png", "image/png")),
        [0xff, 0xd8, 0xff, ..] => Ok(("jpeg", "image/jpeg")),
        [b'G', b'I', b'F', b'8', ..] => Ok(("gif", "image/gif")),
        _ => Err("Google Docs takes PNG, JPEG and GIF images.".into()),
    }
}

/// The smallest Word file that shows one image.
fn word_file(image: &[u8], (w, h): (u32, u32)) -> Result<Vec<u8>, String> {
    let (ext, mime) = kind(image)?;
    // Word counts in EMU, 9525 to a pixel. Within a page, or it may be cut.
    let scale = (600.0 / w.max(1) as f64).min(800.0 / h.max(1) as f64).min(1.0);
    let emu = |n: u32| ((n.max(1) as f64 * scale * 9525.0) as u64).max(9525);
    let (cx, cy) = (emu(w), emu(h));
    const XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
    const DOC: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    const PKG: &str = "http://schemas.openxmlformats.org/package/2006";
    const DRAW: &str = "http://schemas.openxmlformats.org/drawingml/2006";
    let types = format!(
        r#"{XML}<Types xmlns="{PKG}/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="{ext}" ContentType="{mime}"/><Override PartName="/word/document.xml" ContentType="{WORD}.main+xml"/></Types>"#
    );
    let link = |kind: &str, to: &str| {
        format!(
            r#"{XML}<Relationships xmlns="{PKG}/relationships"><Relationship Id="rId1" Type="{DOC}/{kind}" Target="{to}"/></Relationships>"#
        )
    };
    let body = format!(
        r#"{XML}<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="{DOC}" xmlns:wp="{DRAW}/wordprocessingDrawing" xmlns:a="{DRAW}/main" xmlns:pic="{DRAW}/picture"><w:body><w:p><w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="{cx}" cy="{cy}"/><wp:docPr id="1" name="image"/><a:graphic><a:graphicData uri="{DRAW}/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="1" name="image"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rId1"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p></w:body></w:document>"#
    );
    Ok(zip(&[
        ("[Content_Types].xml", types.as_bytes()),
        ("_rels/.rels", link("officeDocument", "word/document.xml").as_bytes()),
        ("word/document.xml", body.as_bytes()),
        ("word/_rels/document.xml.rels", link("image", &format!("media/image1.{ext}")).as_bytes()),
        (&format!("word/media/image1.{ext}"), image),
    ]))
}

fn crc32(bytes: &[u8]) -> u32 {
    let table: [u32; 256] =
        std::array::from_fn(|i| (0..8).fold(i as u32, |c, _| if c & 1 == 1 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 }));
    !bytes.iter().fold(!0, |c, b| table[(c as u8 ^ b) as usize] ^ (c >> 8))
}

/// A zip file without compression, which images do not need.
fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let (mut out, mut index) = (vec![], vec![]);
    for (name, data) in files {
        let at = out.len() as u32;
        let mut about = vec![];
        for n in [10u16, 0, 0, 0, 0x21] {
            about.extend(n.to_le_bytes()); // Version, flags, method, time, date.
        }
        for n in [crc32(data), data.len() as u32, data.len() as u32] {
            about.extend(n.to_le_bytes());
        }
        about.extend((name.len() as u16).to_le_bytes());
        about.extend([0; 2]);
        out.extend(b"PK\x03\x04");
        out.extend(&about);
        out.extend(name.as_bytes());
        out.extend(*data);
        index.extend(b"PK\x01\x02\x0a\x00");
        index.extend(&about);
        index.extend([0; 10]);
        index.extend(at.to_le_bytes());
        index.extend(name.as_bytes());
    }
    let (count, start) = (files.len() as u16, out.len() as u32);
    out.extend(&index);
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend(count.to_le_bytes());
    out.extend(count.to_le_bytes());
    out.extend((index.len() as u32).to_le_bytes());
    out.extend(start.to_le_bytes());
    out.extend([0; 2]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_an_image_in_a_word_file() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        assert!(word_file(b"<svg/>", (1, 1)).is_err());
        let png = include_bytes!("../icons/32x32.png");
        let file = word_file(png, (32, 32)).unwrap();
        assert!(file.windows(png.len()).any(|w| w == png));
        // For looking at it with other programs.
        if let Ok(to) = std::env::var("GRAPHLO_WORD_FILE") {
            std::fs::write(to, file).unwrap();
        }
    }
}
