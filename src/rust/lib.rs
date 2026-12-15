/*
Based on
* https://github.com/RazrFalcon/resvg/blob/master/crates/resvg/src/main.rs
* https://github.com/mrdotb/resvg_nif/blob/master/native/resvg/src/lib.rs
*/

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use resvg::usvg::{FontdbResolver, Resolvers, fontdb};
use std::sync::{Once, OnceLock};

// Process level lock to allow multiple process to not call start many times
static START: Once = Once::new();

// fontdb::Database is Send + Sync (font data behind Arc, not Rc), required by OnceLock.
static SYSTEM_FONTDB: OnceLock<fontdb::Database> = OnceLock::new();

fn get_system_fontdb() -> &'static fontdb::Database {
    SYSTEM_FONTDB.get_or_init(|| {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        db
    })
}

struct FontFamilies {
    serif: &'static str,
    sans_serif: &'static str,
    cursive: &'static str,
    fantasy: &'static str,
    monospace: &'static str,
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
const DEFAULT_FONT_FAMILIES: FontFamilies = FontFamilies {
    serif: "Times New Roman",
    sans_serif: "Arial",
    cursive: "Comic Sans MS",
    fantasy: "Impact",
    monospace: "Courier New",
};

#[cfg(target_os = "linux")]
const DEFAULT_FONT_FAMILIES: FontFamilies = FontFamilies {
    serif: "Liberation Serif",
    sans_serif: "Liberation Sans",
    cursive: "Comic Neue",
    fantasy: "Anton",
    monospace: "Liberation Mono",
};

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
const DEFAULT_FONT_FAMILIES: FontFamilies = FontFamilies {
    serif: "serif",
    sans_serif: "sans-serif",
    cursive: "cursive",
    fantasy: "fantasy",
    monospace: "monospace",
};

#[derive(Clone, Copy, PartialEq, Debug)]
enum FitTo {
    /// Keep original size.
    Original,
    /// Scale to width.
    Width(u32),
    /// Scale to height.
    Height(u32),
    /// Scale to size.
    Size(u32, u32),
    /// Zoom by factor.
    Zoom(f32),
}

/// A simple stderr logger.
static LOGGER: SimpleLogger = SimpleLogger;
struct SimpleLogger;
impl log::Log for SimpleLogger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::LevelFilter::Warn
    }

    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            let target = if !record.target().is_empty() {
                record.target()
            } else {
                record.module_path().unwrap_or_default()
            };

            let line = record.line().unwrap_or(0);
            let args = record.args();

            match record.level() {
                log::Level::Error => println!("Error (in {}:{}): {}", target, line, args),
                log::Level::Warn => println!("Warning (in {}:{}): {}", target, line, args),
                log::Level::Info => println!("Info (in {}:{}): {}", target, line, args),
                log::Level::Debug => println!("Debug (in {}:{}): {}", target, line, args),
                log::Level::Trace => println!("Trace (in {}:{}): {}", target, line, args),
            }
        }
    }

    fn flush(&self) {}
}

impl FitTo {
    fn fit_to_size(&self, size: resvg::tiny_skia::IntSize) -> Option<resvg::tiny_skia::IntSize> {
        match *self {
            FitTo::Original => Some(size),
            FitTo::Width(w) => size.scale_to_width(w),
            FitTo::Height(h) => size.scale_to_height(h),
            FitTo::Size(w, h) => resvg::tiny_skia::IntSize::from_wh(w, h).map(|s| size.scale_to(s)),
            FitTo::Zoom(z) => size.scale_by(z),
        }
    }

    fn fit_to_transform(&self, size: resvg::tiny_skia::IntSize) -> resvg::tiny_skia::Transform {
        let size1 = size.to_size();
        let size2 = match self.fit_to_size(size) {
            Some(v) => v.to_size(),
            None => return resvg::tiny_skia::Transform::default(),
        };
        resvg::tiny_skia::Transform::from_scale(
            size2.width() / size1.width(),
            size2.height() / size1.height(),
        )
    }
}
struct Opts {
    //  font_size: u32,
    serif_family: Option<String>,
    sans_serif_family: Option<String>,
    cursive_family: Option<String>,
    fantasy_family: Option<String>,
    monospace_family: Option<String>,
    background: Option<svgtypes::Color>,
    font_files: Option<Vec<String>>,
    font_dirs: Option<Vec<String>>,
    font_data: Option<Vec<Vec<u8>>>,
    // Abstract Classes
    fit_to: FitTo,
    usvg_opt: resvg::usvg::Options,
    // Renderers
    skip_system_fonts: bool,
}

#[allow(clippy::too_many_arguments)]
fn load_fonts(
    fontdb: &mut resvg::usvg::fontdb::Database,
    font_files: &Option<Vec<String>>,
    font_dirs: &Option<Vec<String>>,
    font_data: Option<Vec<Vec<u8>>>,
    serif_family: Option<String>,
    sans_serif_family: Option<String>,
    cursive_family: Option<String>,
    fantasy_family: Option<String>,
    monospace_family: Option<String>,
    skip_system_fonts: bool,
) {
    if let Some(font_files) = font_files {
        for path in font_files {
            if let Err(e) = fontdb.load_font_file(path) {
                log::warn!("Failed to load '{}' cause {}.", path, e);
            }
        }
    }

    if let Some(font_dirs) = font_dirs {
        for path in font_dirs {
            fontdb.load_fonts_dir(path);
        }
    }

    // fontdb logs and skips data it cannot parse as a font.
    for data in font_data.into_iter().flatten() {
        fontdb.load_font_data(data);
    }

    let use_system_mapping = cfg!(target_os = "linux") && !skip_system_fonts;
    let family_name = |fontdb: &fontdb::Database,
                       family: Option<String>,
                       generic: fontdb::Family<'_>,
                       default: &str| {
        family.unwrap_or_else(|| {
            if use_system_mapping
                && !fontdb
                    .faces()
                    .any(|face| face.families.iter().any(|(name, _)| name == default))
            {
                fontdb.family_name(&generic).to_owned()
            } else {
                default.to_owned()
            }
        })
    };
    fontdb.set_serif_family(family_name(
        fontdb,
        serif_family,
        fontdb::Family::Serif,
        DEFAULT_FONT_FAMILIES.serif,
    ));
    fontdb.set_sans_serif_family(family_name(
        fontdb,
        sans_serif_family,
        fontdb::Family::SansSerif,
        DEFAULT_FONT_FAMILIES.sans_serif,
    ));
    fontdb.set_cursive_family(family_name(
        fontdb,
        cursive_family,
        fontdb::Family::Cursive,
        DEFAULT_FONT_FAMILIES.cursive,
    ));
    fontdb.set_fantasy_family(family_name(
        fontdb,
        fantasy_family,
        fontdb::Family::Fantasy,
        DEFAULT_FONT_FAMILIES.fantasy,
    ));
    fontdb.set_monospace_family(family_name(
        fontdb,
        monospace_family,
        fontdb::Family::Monospace,
        DEFAULT_FONT_FAMILIES.monospace,
    ));
}

fn svg_to_skia_color(color: svgtypes::Color) -> resvg::tiny_skia::Color {
    resvg::tiny_skia::Color::from_rgba8(color.red, color.green, color.blue, color.alpha)
}

fn render_svg(
    background: Option<svgtypes::Color>,
    fit_to: FitTo,
    tree: &resvg::usvg::Tree,
) -> Result<resvg::tiny_skia::Pixmap, String> {
    let original_size = tree.size().to_int_size();

    let final_size = fit_to
        .fit_to_size(original_size)
        .ok_or("Failed to calculate scaled size")?;

    let mut pixmap = resvg::tiny_skia::Pixmap::new(final_size.width(), final_size.height())
        .ok_or("Failed to create pixmap")?;

    if let Some(background) = background {
        pixmap.fill(svg_to_skia_color(background));
    }

    let ts = fit_to.fit_to_transform(original_size);
    resvg::render(tree, ts, &mut pixmap.as_mut());

    Ok(pixmap)
}

fn resvg_magic(options: Opts, svg_string: String) -> Result<Vec<u8>, String> {
    let xml_tree = {
        let xml_opt = resvg::usvg::roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        };
        resvg::usvg::roxmltree::Document::parse_with_options(&svg_string, xml_opt)
            .map_err(|e| e.to_string())
    }?;
    let resolver = FontdbResolver::new(move || {
        let mut fontdb = if !options.skip_system_fonts {
            // Clone is O(N) in face-metadata strings but font binary data stays behind Arc.
            get_system_fontdb().clone()
        } else {
            let no_font_files = options.font_files.as_ref().is_none_or(|v| v.is_empty());
            let no_font_dirs = options.font_dirs.as_ref().is_none_or(|v| v.is_empty());
            let no_font_data = options.font_data.as_ref().is_none_or(|v| v.is_empty());

            if no_font_files && no_font_dirs && no_font_data {
                log::warn!(
                    "No fonts provided and system fonts are skipped. Text might not be rendered."
                );
            }
            fontdb::Database::new()
        };

        load_fonts(
            &mut fontdb,
            &options.font_files,
            &options.font_dirs,
            options.font_data,
            options.serif_family,
            options.sans_serif_family,
            options.cursive_family,
            options.fantasy_family,
            options.monospace_family,
            options.skip_system_fonts,
        );
        fontdb
    });
    let resolvers = Resolvers {
        font: &resolver,
        ..Default::default()
    };
    let tree = resvg::usvg::Tree::from_xmltree(&xml_tree, &options.usvg_opt, &resolvers)
        .map_err(|e| e.to_string())?;
    let pixmap = render_svg(options.background, options.fit_to, &tree)?;
    pixmap.encode_png().map_err(|e| e.to_string())
}

/// Render an SVG to PNG bytes.
///
/// Accepts either ``svg_string`` or ``svg_path`` (not both required).
/// ``svg_path`` also supports ``.svgz`` (gzip-compressed) files.
///
/// :param svg_string: SVG markup as a UTF-8 string.
/// :type svg_string: str | None
/// :param svg_path: File path to an SVG (or ``.svgz``) file.
/// :type svg_path: str | None
/// :param background: CSS color for the canvas background, e.g. ``"#ffffff"``.
/// :type background: str | None
/// :param skip_system_fonts: Skip loading system fonts. Pass font files/dirs manually if enabled.
/// :type skip_system_fonts: bool
/// :param log_information: Print resvg debug logs to stdout.
/// :type log_information: bool
/// :param width: Target render width in pixels.
/// :type width: int | None
/// :param height: Target render height in pixels.
/// :type height: int | None
/// :param zoom: Zoom multiplier applied to the original size.
/// :type zoom: float | None
/// :param dpi: Dots-per-inch for the render (``0`` = SVG default).
/// :type dpi: float
/// :param style_sheet: CSS stylesheet string applied during parsing.
/// :type style_sheet: str | None
/// :param resources_dir: Directory resolved for ``xlink:href`` resource references.
/// :type resources_dir: str | None
/// :param languages: Preferred language list for ``<switch>`` elements.
/// :type languages: list[str]
/// :param font_size: Default font size in pixels.
/// :type font_size: float
/// :param font_family: Default (generic) font family.
/// :type font_family: str | None
/// :param serif_family: Serif generic font family override.
/// :type serif_family: str | None
/// :param sans_serif_family: Sans-serif generic font family override.
/// :type sans_serif_family: str | None
/// :param cursive_family: Cursive generic font family override.
/// :type cursive_family: str | None
/// :param fantasy_family: Fantasy generic font family override.
/// :type fantasy_family: str | None
/// :param monospace_family: Monospace generic font family override.
/// :type monospace_family: str | None
/// :param font_files: Explicit font file paths (``.ttf``, ``.otf``, etc.) to load.
/// :type font_files: list[str] | None
/// :param font_dirs: Directories recursively scanned for font files.
/// :type font_dirs: list[str] | None
/// :param shape_rendering: Shape rendering policy. One of ``"optimize_speed"``, ``"crisp_edges"``, ``"geometric_precision"``.
/// :type shape_rendering: str
/// :param text_rendering: Text rendering policy. One of ``"optimize_speed"``, ``"optimize_legibility"``, ``"geometric_precision"``.
/// :type text_rendering: str
/// :param image_rendering: Image rendering policy. One of ``"optimize_quality"``, ``"optimize_speed"``.
/// :type image_rendering: str
/// :param font_data: Font contents (TrueType or OpenType ``bytes``) loaded from memory.
/// :type font_data: list[bytes] | None
/// :param max_depth: Maximum SVG nesting depth during parsing. Defaults to 1024.
/// :type max_depth: int
/// :returns: PNG-encoded image data.
/// :rtype: bytes
/// :raises ValueError: On empty/invalid SVG, bad option values, unparseable background color, or render failure.
#[allow(clippy::too_many_arguments)]
#[pyfunction]
#[pyo3(signature = (
    svg_string= None,
    svg_path = None,
    background = None,
    skip_system_fonts= false,
    log_information = false,
    width = None,
    height= None,
    zoom = None,
    dpi = 0.0,
    style_sheet = None,
    resources_dir = None,
    languages = vec![],
    font_size = 16.0,
    font_family = None,
    serif_family = None,
    sans_serif_family = None,
    cursive_family = None,
    fantasy_family = None,
    monospace_family = None,
    font_files = None,
    font_dirs = None,
    shape_rendering = "geometric_precision".to_owned(),
    text_rendering = "optimize_legibility".to_owned(),
    image_rendering = "optimize_quality".to_owned(),
    font_data = None,
    max_depth = resvg::usvg::DEFAULT_MAX_DEPTH,
    ))]
fn svg_to_bytes(
    svg_string: Option<String>,
    svg_path: Option<String>,
    // Background
    background: Option<String>,
    // Skip System Fonts
    skip_system_fonts: Option<bool>,
    // Log informations
    log_information: Option<bool>,
    // Control width, height, zoom, dpi
    width: Option<u32>,
    height: Option<u32>,
    zoom: Option<f32>,
    dpi: Option<f32>,
    // Style Sheet
    style_sheet: Option<String>,
    // Resource Directory
    resources_dir: Option<String>,
    // Fonts
    languages: Option<Vec<String>>,
    font_size: Option<f32>,
    font_family: Option<String>,
    serif_family: Option<String>,
    sans_serif_family: Option<String>,
    cursive_family: Option<String>,
    fantasy_family: Option<String>,
    monospace_family: Option<String>,
    // Font files and directories
    font_files: Option<Vec<String>>,
    font_dirs: Option<Vec<String>>,
    // Effects based
    shape_rendering: String,
    text_rendering: String,
    image_rendering: String,
    font_data: Option<Vec<Vec<u8>>>,
    max_depth: u32,
) -> PyResult<Vec<u8>> {
    if log_information.unwrap_or(false) {
        START.call_once(|| {
            if let Ok(()) = log::set_logger(&LOGGER) {
                log::set_max_level(log::LevelFilter::Warn);
            }
        })
    }

    let mut _svg_string = String::new();
    if let Some(svg_string) = svg_string {
        _svg_string = svg_string;
    }

    // Only check for path if provided string is empty
    if _svg_string.is_empty()
        && let Some(svg_path) = svg_path
        && std::path::Path::new(&svg_path).exists()
    {
        let mut svg_data = std::fs::read(&svg_path)
            .map_err(|e| PyValueError::new_err(format!("Failed to read '{}': {}", svg_path, e)))?;
        if svg_data.starts_with(&[0x1f, 0x8b]) {
            svg_data = resvg::usvg::decompress_svgz(&svg_data).map_err(|e| {
                PyValueError::new_err(format!("Failed to decompress '{}': {}", svg_path, e))
            })?;
        };
        _svg_string = std::str::from_utf8(&svg_data)
            .map_err(|e| {
                PyValueError::new_err(format!("'{}' is not valid UTF-8: {}", svg_path, e))
            })?
            .to_owned();
    }

    if _svg_string.is_empty() {
        return Err(PyValueError::new_err(
            "`svg_string` is empty or `svg_path` contains empty invalid svg",
        ));
    }

    let mut fit_to = FitTo::Original;
    let mut default_size = resvg::usvg::Size::from_wh(100.0, 100.0).unwrap();

    let positive_dimension = |name: &str, value: u32| {
        if value == 0 {
            Err(PyValueError::new_err(format!(
                "The value of '{}' must be a positive integer",
                name
            )))
        } else {
            Ok(value as f32)
        }
    };

    if let (Some(w), Some(h)) = (width, height) {
        let (w_f, h_f) = (
            positive_dimension("width", w)?,
            positive_dimension("height", h)?,
        );
        default_size = resvg::usvg::Size::from_wh(w_f, h_f)
            .ok_or_else(|| PyValueError::new_err("Failed to build a size from 'width'/'height'"))?;
        fit_to = FitTo::Size(w, h);
    } else if let Some(w) = width {
        let w_f = positive_dimension("width", w)?;
        default_size = resvg::usvg::Size::from_wh(w_f, 100.0)
            .ok_or_else(|| PyValueError::new_err("Failed to build a size from 'width'"))?;
        fit_to = FitTo::Width(w);
    } else if let Some(h) = height {
        let h_f = positive_dimension("height", h)?;
        default_size = resvg::usvg::Size::from_wh(100.0, h_f)
            .ok_or_else(|| PyValueError::new_err("Failed to build a size from 'height'"))?;
        fit_to = FitTo::Height(h);
    } else if let Some(z) = zoom {
        if !z.is_finite() || z <= 0.0 {
            return Err(PyValueError::new_err(
                "The value of 'zoom' must be a positive finite number",
            ));
        }
        fit_to = FitTo::Zoom(z);
    }

    let dpi_value = dpi.unwrap_or(0.0);
    if !dpi_value.is_finite() || dpi_value < 0.0 {
        return Err(PyValueError::new_err(
            "The value of 'dpi' must be a non-negative finite number",
        ));
    }

    let font_size_value = font_size.unwrap_or(16.0);
    if !font_size_value.is_finite() || font_size_value <= 0.0 {
        return Err(PyValueError::new_err(
            "The value of 'font_size' must be a positive finite number",
        ));
    }

    let _shape_rendering = match shape_rendering.as_ref() {
        "optimize_speed" => resvg::usvg::ShapeRendering::OptimizeSpeed,
        "crisp_edges" => resvg::usvg::ShapeRendering::CrispEdges,
        "geometric_precision" => resvg::usvg::ShapeRendering::GeometricPrecision,
        _ => {
            return Err(PyValueError::new_err(format!(
                "The value of 'shape_rendering' must be one of 'optimize_speed','crisp_edges','geometric_precision'.It is currently '{}'",
                shape_rendering
            )));
        }
    };

    let _text_rendering = match text_rendering.as_ref() {
        "optimize_speed" => resvg::usvg::TextRendering::OptimizeSpeed,
        "optimize_legibility" => resvg::usvg::TextRendering::OptimizeLegibility,
        "geometric_precision" => resvg::usvg::TextRendering::GeometricPrecision,
        _ => {
            return Err(PyValueError::new_err(format!(
                "The value of 'text_rendering' must be one of 'optimize_speed','optimize_legibility','geometric_precision'. It is currently '{}'",
                text_rendering
            )));
        }
    };

    let _image_rendering = match image_rendering.as_ref() {
        "optimize_quality" => resvg::usvg::ImageRendering::OptimizeQuality,
        "optimize_speed" => resvg::usvg::ImageRendering::OptimizeSpeed,
        _ => {
            return Err(PyValueError::new_err(format!(
                "The value of 'image_rendering' must be one of 'optimize_quality','optimize_speed'. It is currently '{}'",
                image_rendering
            )));
        }
    };

    let _resources_dir = match resources_dir {
        Some(value) => Some(std::fs::canonicalize(value)?),
        None => None,
    };

    let _background = match background {
        Some(color_str) => match color_str.parse::<svgtypes::Color>() {
            Ok(color) => Some(color),
            Err(error) => {
                return Err(PyValueError::new_err(format!(
                    "Error background: {}",
                    error
                )));
            }
        },
        None => None,
    };

    let usvg_options = resvg::usvg::Options {
        resources_dir: _resources_dir,
        dpi: dpi_value,
        font_family: font_family.unwrap_or_else(|| DEFAULT_FONT_FAMILIES.serif.to_owned()),
        font_size: font_size_value,
        languages: languages.unwrap_or(vec![]),
        shape_rendering: _shape_rendering,
        text_rendering: _text_rendering,
        image_rendering: _image_rendering,
        style_sheet: Some(style_sheet.unwrap_or_default()),
        default_size,
        max_depth,
    };

    let options = Opts {
        usvg_opt: usvg_options,
        background: _background,
        skip_system_fonts: skip_system_fonts.unwrap_or(false),
        fit_to,
        serif_family,
        sans_serif_family,
        cursive_family,
        fantasy_family,
        monospace_family,
        font_files,
        font_dirs,
        font_data,
    };
    match resvg_magic(options, _svg_string.trim().to_owned()) {
        Ok(pixmap) => Ok(pixmap),
        Err(e) => Err(PyValueError::new_err(e)),
    }
}

fn get_version() -> &'static str {
    static VERSION: std::sync::OnceLock<String> = std::sync::OnceLock::new();

    VERSION.get_or_init(|| env!("CARGO_PKG_VERSION").to_owned())
}

fn get_author() -> &'static str {
    static AUTHOR: std::sync::OnceLock<String> = std::sync::OnceLock::new();

    AUTHOR.get_or_init(|| env!("CARGO_PKG_AUTHORS").to_owned())
}
fn get_resvg_version() -> &'static str {
    static RESVG_VERSION: std::sync::OnceLock<String> = std::sync::OnceLock::new();

    RESVG_VERSION.get_or_init(|| env!("DEP_RESVG_VERSION").to_owned())
}

/// A Python module implemented in Rust.
#[pymodule(gil_used = false)]
fn resvg_py(_py: Python, m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("__version__", get_version())?;
    m.add("__author__", get_author())?;
    m.add("__resvg_version__", get_resvg_version())?;
    m.add_function(wrap_pyfunction!(svg_to_bytes, m)?)?;

    Ok(())
}
