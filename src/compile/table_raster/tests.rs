use crate::{
    compile::{CompileFormat, CompileSection, CompileSectionRole, CompileSettings, TableOptions},
    project::Project,
    rich_text::{FormatChange, RichText, TextColor},
};
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
};

struct FixtureDir(PathBuf);

impl FixtureDir {
    fn new() -> Self {
        let path =
            std::env::temp_dir().join(format!("scribbler-table-raster-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for FixtureDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn project(widths: [u32; 2]) -> Project {
    let mut project = Project::new("Fixture");
    let item = &mut project.items[0].children[0];
    item.text = "Before raster\nAfter raster".into();
    let anchor = item.text.find("After").unwrap();
    let mut rich = RichText::default();
    for label in ["First grid", "Second grid"] {
        let id = rich.insert_table_at(&item.text, anchor, 2, 2).unwrap();
        let table = rich.table_mut(id).unwrap();
        table.set_column_widths_twips(widths.to_vec());
        assert!(table.set_cell(0, 0, label));
        assert!(table.set_cell(1, 0, "Left column"));
        assert!(table.set_cell(1, 1, "Right column"));
        let mut style = RichText::default();
        style.apply(
            label,
            0..label.len(),
            FormatChange::Highlight(Some(TextColor::rgb(250, 200, 30))),
        );
        assert!(table.set_cell_formatting(0, 0, style));
        assert!(table.merge_horizontal(0, 0, 2));
    }
    item.rich_text = Some(rich);
    project
}

fn export(
    project: &Project,
    format: CompileFormat,
    options: TableOptions,
    path: &Path,
) -> io::Result<()> {
    let settings = CompileSettings {
        format,
        table_options: options,
        ..Default::default()
    };
    settings.export_word_processing_with_author_defaults(
        project,
        [CompileSection {
            item: &project.items[0].children[0],
            role: CompileSectionRole::MainText,
        }]
        .into_iter(),
        "Fixture",
        None,
        path,
    )
}

fn unzip(path: &Path, entry: &str) -> Vec<u8> {
    let output = Command::new("/usr/bin/unzip")
        .arg("-p")
        .arg(path)
        .arg(entry)
        .output()
        .unwrap();
    assert!(output.status.success());
    output.stdout
}

fn assert_raster(bytes: &[u8], width: u32) -> u32 {
    let image = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .unwrap()
        .to_rgb8();
    assert_eq!(image.width(), width);
    assert!(image.height() > 10);
    assert_eq!(&bytes[37..50], b"pHYs\x00\x00\x0b\x13\x00\x00\x0b\x13\x01");
    assert!(
        image.rows().any(|row| {
            row.filter(|pixel| pixel.0.iter().all(|&component| component < 240))
                .count()
                > (width * 3 / 4) as usize
        }),
        "Raster lacks a horizontal grid line"
    );
    assert!(
        image.pixels().any(|pixel| {
            let [red, green, blue] = pixel.0;
            red > 180 && green > 100 && blue < 150
        }),
        "Raster lacks styled cell highlighting"
    );
    image.height()
}

#[test]
fn cto_t04_raster_native_order_stitching_72_dpi_and_format_gates() {
    let dir = FixtureDir::new();
    let project = project([2_600, 4_400]);
    let first_table = project.items[0].children[0]
        .rich_text
        .as_ref()
        .unwrap()
        .tables()
        .first()
        .unwrap();
    let (raster_source, _) = super::super::rtf::raster_source(first_table, None);
    assert!(raster_source.contains(r"\clbrdrt\brdrs\brdrw15"));
    for (stitch, width, count) in [(false, 280, 2), (false, 180, 2), (true, 180, 1)] {
        let options = TableOptions {
            stitch,
            rasterize: true,
            maximum_image_width: Some(width),
            ..TableOptions::default()
        };
        let path = dir.0.join("fixture.docx");
        export(&project, CompileFormat::Docx, options, &path).unwrap();
        let xml = String::from_utf8(unzip(&path, "word/document.xml")).unwrap();
        assert_eq!(xml.matches("<w:drawing>").count(), count);
        assert!(!xml.contains("<w:tbl>"));
        assert!(xml.find("Before").unwrap() < xml.find("<w:drawing>").unwrap());
        assert!(xml.rfind("</w:drawing></w:r></w:p>").unwrap() < xml.find("After raster").unwrap());
        for index in 1..=count {
            let data = unzip(&path, &format!("word/media/image{index}.png"));
            let height = assert_raster(&data, width as u32);
            assert!(xml.contains(&format!(
                "<wp:extent cx=\"{}\" cy=\"{}\"/>",
                width * 12_700,
                height * 12_700
            )));
        }

        let path = dir.0.join("fixture.rtf");
        export(&project, CompileFormat::Rtf, options, &path).unwrap();
        let rtf = fs::read_to_string(&path).unwrap();
        assert_eq!(rtf.matches(r"\pict\pngblip").count(), count);
        assert!(!rtf.contains(r"\trowd"));
        assert!(rtf.find("Before").unwrap() < rtf.find(r"\pict").unwrap());
        assert!(rtf.rfind(r"}\par").unwrap() < rtf.find("After raster").unwrap());
        for picture in rtf.split(r"{\pict\pngblip").skip(1) {
            let (dimensions, body) = picture.split_once('\n').unwrap();
            let hex = body.split_once('}').unwrap().0;
            let digits = hex.split_whitespace().collect::<String>();
            let bytes = (0..digits.len())
                .step_by(2)
                .map(|index| u8::from_str_radix(&digits[index..index + 2], 16).unwrap())
                .collect::<Vec<_>>();
            let height = assert_raster(&bytes, width as u32);
            assert_eq!(
                dimensions,
                format!(
                    r"\picw{width}\pich{height}\picwgoal{}\pichgoal{}",
                    width * 20,
                    height * 20
                )
            );
        }
        let text = Command::new("/usr/bin/textutil")
            .args(["-convert", "txt", "-stdout"])
            .arg(&path)
            .output()
            .unwrap();
        assert!(text.status.success());
        let text = String::from_utf8(text.stdout).unwrap();
        assert_eq!(
            text.replace('\u{fffc}', "")
                .split_whitespace()
                .collect::<Vec<_>>(),
            ["Before", "raster", "After", "raster",]
        );
    }

    let path = dir.0.join("fixture.rtfd");
    let options = TableOptions {
        stitch: true,
        rasterize: true,
        ..TableOptions::default()
    };
    export(&project, CompileFormat::Rtfd, options, &path).unwrap();
    let rtf = fs::read_to_string(path.join("TXT.rtf")).unwrap();
    assert_eq!(rtf.matches(r"\lastrow\row").count(), 1);
    assert!(!rtf.contains(r"\pict"));
    for format in [CompileFormat::PlainText, CompileFormat::Ebook] {
        assert!(!format.supports_table_stitching());
        assert!(!format.supports_table_rasterization());
    }
}

#[test]
fn cto_t05_raster_uses_fallback_width_and_preserves_previous_export_on_failure() {
    let dir = FixtureDir::new();
    let source = project([12_000, 12_000]);
    let original = source.clone();
    let oversized = project([1_500_000, 1_500_000]);
    let oversized_original = oversized.clone();
    for format in [CompileFormat::Docx, CompileFormat::Rtf] {
        let path = dir.0.join(format!("fixture.{}", format.extension()));
        for maximum_image_width in [None, Some(0), Some(-20)] {
            let options = TableOptions {
                rasterize: true,
                maximum_image_width,
                ..TableOptions::default()
            };
            export(&source, format, options, &path).unwrap();
            let before = fs::read(&path).unwrap();
            if format == CompileFormat::Docx {
                assert_raster(&unzip(&path, "word/media/image1.png"), 1_000);
            } else {
                assert!(String::from_utf8_lossy(&before).contains(r"\pict\pngblip\picw1000\pich"));
            }
            let error = export(&oversized, format, options, &path).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
            assert_eq!(fs::read(&path).unwrap(), before);
        }
    }
    assert_eq!(source, original);
    assert_eq!(oversized, oversized_original);
}
