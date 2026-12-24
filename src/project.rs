//! `.snipi` project files: the full layered document as JSON, with each snip stored
//! as an embedded PNG. Re-opening a project restores every layer fully editable.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::model::Document;

pub const EXTENSION: &str = "snipi";
const FORMAT_TAG: &str = "snipi-project";
/// 2 added blur and step layers.
const FORMAT_VERSION: u32 = 2;

#[derive(Serialize, Deserialize)]
struct ProjectFile {
    format: String,
    version: u32,
    document: Document,
}

pub fn to_bytes(doc: &Document) -> Result<Vec<u8>, String> {
    let file = ProjectFile { format: FORMAT_TAG.into(), version: FORMAT_VERSION, document: doc.clone() };
    serde_json::to_vec(&file).map_err(|e| format!("Could not encode project: {e}"))
}

pub fn from_bytes(bytes: &[u8]) -> Result<Document, String> {
    let file: ProjectFile =
        serde_json::from_slice(bytes).map_err(|e| format!("Not a valid Snipi project: {e}"))?;
    if file.format != FORMAT_TAG {
        return Err("Not a Snipi project file.".into());
    }
    if file.version > FORMAT_VERSION {
        return Err(format!(
            "This project was saved by a newer version of Snipi (format {}).",
            file.version
        ));
    }
    let mut doc = file.document;
    doc.refresh_image_uids();
    Ok(doc)
}

pub fn save(path: &Path, doc: &Document) -> Result<(), String> {
    let bytes = to_bytes(doc)?;
    // Write to a temp file first so a failed save never destroys an existing project.
    let tmp = path.with_extension("snipi.tmp");
    std::fs::write(&tmp, bytes).map_err(|e| format!("Could not write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("Could not save {}: {e}", path.display()))
}

pub fn load(path: &Path) -> Result<Document, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Could not read {}: {e}", path.display()))?;
    from_bytes(&bytes)
}

/// serde adapter: `Arc<RgbaImage>` <-> base64-encoded PNG string.
pub mod png_base64 {
    use std::io::Cursor;
    use std::sync::Arc;

    use base64::Engine as _;
    use image::RgbaImage;
    use serde::{de::Error as _, Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(img: &Arc<RgbaImage>, s: S) -> Result<S::Ok, S::Error> {
        let mut png = Vec::new();
        img.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .map_err(serde::ser::Error::custom)?;
        s.serialize_str(&base64::engine::general_purpose::STANDARD.encode(png))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Arc<RgbaImage>, D::Error> {
        let text = String::deserialize(d)?;
        let png = base64::engine::general_purpose::STANDARD.decode(text).map_err(D::Error::custom)?;
        let img = image::load_from_memory_with_format(&png, image::ImageFormat::Png)
            .map_err(D::Error::custom)?;
        Ok(Arc::new(img.to_rgba8()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{CropRect, FontChoice, ImageLayer, LayerKind, TextLayer};
    use egui::{pos2, Color32};
    use std::sync::Arc;

    fn sample() -> Document {
        let mut img = image::RgbaImage::from_pixel(7, 5, image::Rgba([1, 2, 3, 255]));
        img.put_pixel(6, 4, image::Rgba([250, 0, 0, 128]));
        let mut layer = ImageLayer::new(Arc::new(img), pos2(3.5, -2.0));
        layer.crop = CropRect { x: 1, y: 1, w: 6, h: 4 };
        layer.scale = 1.5;
        let mut d = Document::default();
        d.add(LayerKind::Image(layer));
        d.add(LayerKind::Text(TextLayer {
            pos: pos2(1.0, 2.0),
            text: "Line 1\nLine 2 — ünïcødé".into(),
            size: 18.0,
            color: Color32::from_rgb(10, 20, 30),
            background: Color32::from_rgba_unmultiplied(255, 255, 0, 200),
            bold: true,
            font: FontChoice::Consolas,
        }));
        d
    }

    #[test]
    fn roundtrip_preserves_everything_editable() {
        let doc = sample();
        let loaded = from_bytes(&to_bytes(&doc).unwrap()).unwrap();
        assert_eq!(loaded.layers.len(), 2);
        // Pixels survive.
        let (a, b) = match (&doc.layers[0].kind, &loaded.layers[0].kind) {
            (LayerKind::Image(a), LayerKind::Image(b)) => (a, b),
            _ => panic!("expected image layers"),
        };
        assert_eq!(a.image.as_raw(), b.image.as_raw());
        assert_eq!((a.crop, a.pos, a.scale), (b.crop, b.pos, b.scale));
        // uids are refreshed on load (texture cache safety) but everything else is equal.
        assert_ne!(a.uid, b.uid);
        assert_eq!(doc.layers[1], loaded.layers[1]);
        assert_eq!(loaded.next_id, doc.next_id);
    }

    #[test]
    fn save_and_load_file() {
        let dir = std::env::temp_dir().join(format!("snipi-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("p.snipi");
        save(&path, &sample()).unwrap();
        assert_eq!(load(&path).unwrap().layers.len(), 2);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn rejects_garbage() {
        assert!(from_bytes(b"not json").is_err());
        assert!(from_bytes(br#"{"format":"other","version":1,"document":{"layers":[],"next_id":1}}"#).is_err());
        assert!(from_bytes(br#"{"format":"snipi-project","version":99,"document":{"layers":[],"next_id":1}}"#).is_err());
    }
}
