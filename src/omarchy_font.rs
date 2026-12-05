//! The monospace interface font selected by Omarchy through Fontconfig.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, OnceLock};

use egui::epaint::text::VariationCoords;
use egui::{FontData, FontDefinitions};
use fastframe_fonts::{FontSetup, LocalFont, Monospace, Weight};
use skrifa::MetadataProvider as _;

const MAX_FONT_BYTES: u64 = fastframe_fonts::MAX_FONT_BYTES as u64;

static FONT: OnceLock<Option<OmarchyFonts>> = OnceLock::new();

/// Reads the selected font before the native window is created.
pub(crate) fn prime() {
    let _ = FONT.get_or_init(|| {
        directories::BaseDirs::new().and_then(|dirs| load_for_home(dirs.home_dir()))
    });
}

/// The already loaded Omarchy font, if startup found one.
pub(crate) fn loaded() -> Option<&'static OmarchyFonts> {
    #[cfg(test)]
    {
        None
    }
    #[cfg(not(test))]
    {
        FONT.get().and_then(Option::as_ref)
    }
}

#[derive(Debug)]
pub(crate) struct OmarchyFonts {
    primary: LocalFont,
    monospace: Arc<FontData>,
    additional_weights: Vec<(Weight, Arc<FontData>)>,
}

impl OmarchyFonts {
    /// Makes the selected font lead interface, monospace and weight families.
    pub(crate) fn configure(&self, setup: FontSetup) -> FontSetup {
        setup
            .local_font(self.primary.clone())
            .monospace(Monospace::Font {
                name: "omarchy-monospace-regular".to_owned(),
                data: Arc::clone(&self.monospace),
            })
    }

    /// Uses Fontconfig's closest installed face for non-variable weights.
    pub(crate) fn apply_additional_weights(&self, fonts: &mut FontDefinitions) {
        for (weight, data) in &self.additional_weights {
            let name = format!("omarchy-monospace-{}", weight.name());
            fonts.font_data.insert(name.clone(), Arc::clone(data));
            fonts
                .families
                .entry(weight.family())
                .or_default()
                .insert(0, name);
        }
    }
}

fn load_for_home(home: &Path) -> Option<OmarchyFonts> {
    if !is_omarchy_active(home) {
        return None;
    }

    let regular = resolve_face("Regular")?;
    let primary = LocalFont::load(&regular.path, regular.index).ok()?;
    let monospace = Arc::new(load_face(&regular, Weight::Regular)?);
    let mut additional_weights = Vec::new();
    for (weight, style) in [
        (Weight::Medium, "Medium"),
        (Weight::SemiBold, "SemiBold"),
        (Weight::Bold, "Bold"),
    ] {
        let Some(face) = resolve_face(style) else {
            continue;
        };
        if face == regular {
            // A variable face is already given all four weights by LocalFont.
            continue;
        }
        if let Some(data) = load_face(&face, weight) {
            additional_weights.push((weight, Arc::new(data)));
        }
    }
    Some(OmarchyFonts {
        primary,
        monospace,
        additional_weights,
    })
}

fn is_omarchy_active(home: &Path) -> bool {
    home.join(".config/omarchy").is_dir() && home.join(".local/state/omarchy/current").is_dir()
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FontMatch {
    path: PathBuf,
    index: u32,
}

fn resolve_face(style: &str) -> Option<FontMatch> {
    let pattern = format!("monospace:style={style}");
    let output = Command::new("fc-match")
        .args([pattern.as_str(), "-f", "%{file}\\t%{index}\\n"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    parse_match(std::str::from_utf8(&output.stdout).ok()?)
}

fn parse_match(output: &str) -> Option<FontMatch> {
    let (path, index) = output.trim().split_once('\t')?;
    if path.is_empty() {
        return None;
    }
    Some(FontMatch {
        path: PathBuf::from(path),
        index: index.parse().ok()?,
    })
}

fn load_face(face: &FontMatch, weight: Weight) -> Option<FontData> {
    let metadata = std::fs::metadata(&face.path).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_FONT_BYTES {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(&face.path)
        .ok()?
        .take(MAX_FONT_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_FONT_BYTES {
        return None;
    }

    let font = skrifa::FontRef::from_index(&bytes, face.index).ok()?;
    let outlines = font.outline_glyphs();
    if !['A', 'a', '0'].iter().all(|character| {
        font.charmap()
            .map(*character)
            .is_some_and(|glyph| outlines.get(glyph).is_some())
    }) {
        return None;
    }

    let mut data = FontData::from_owned(bytes);
    data.index = face.index;
    if let Some(axis) = data
        .variation_axes()
        .into_iter()
        .find(|axis| axis.tag.to_be_bytes() == *b"wght")
    {
        data.tweak.coords = VariationCoords::new([(
            b"wght",
            weight.value().clamp(axis.range.min, axis.range.max),
        )]);
    }
    Some(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::FontFamily;

    #[test]
    fn omarchy_is_active_only_when_its_config_and_state_are_present() {
        let home =
            std::env::temp_dir().join(format!("spotifast-omarchy-font-{}", std::process::id()));
        let config = home.join(".config/omarchy");
        let state = home.join(".local/state/omarchy/current");
        let _ = std::fs::remove_dir_all(&home);

        std::fs::create_dir_all(&config).unwrap();
        assert!(!is_omarchy_active(&home));
        std::fs::create_dir_all(&state).unwrap();
        assert!(is_omarchy_active(&home));
        std::fs::remove_dir_all(&config).unwrap();
        assert!(!is_omarchy_active(&home));
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn fontconfig_match_includes_a_font_file_and_collection_index() {
        assert_eq!(
            parse_match("/usr/share/fonts/Mono.ttf\t0\n"),
            Some(FontMatch {
                path: PathBuf::from("/usr/share/fonts/Mono.ttf"),
                index: 0,
            })
        );
        assert_eq!(parse_match("\t0\n"), None);
        assert_eq!(parse_match("/font.ttf\tbad\n"), None);
    }

    #[test]
    fn active_omarchy_registers_its_monospace_face_for_each_interface_weight() {
        let Some(home) = directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf())
        else {
            return;
        };
        if !is_omarchy_active(&home) {
            return;
        }

        let omarchy = load_for_home(&home).expect("the configured Omarchy font loads");
        let setup = omarchy.configure(FontSetup::default());
        let mut fonts = setup.definitions();
        omarchy.apply_additional_weights(&mut fonts);
        assert!(fonts.families[&FontFamily::Proportional][0].starts_with("fastframe-local-"));
        assert_eq!(
            fonts.families[&FontFamily::Monospace][0],
            "omarchy-monospace-regular"
        );
        for weight in Weight::ALL.into_iter().skip(1) {
            assert!(
                fonts.families[&weight.family()][0].starts_with("fastframe-local-")
                    || fonts.families[&weight.family()][0].starts_with("omarchy-monospace-")
            );
        }
    }
}
