use nexoracolor::{lut::Lut, png, Adjustments, Image};
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};
#[test]
fn real_png_lut_pipeline_preserves_input_and_creates_new_output() {
    let id = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir =
        std::env::temp_dir().join(format!("nexoracolor-pipeline-{}-{id}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let source = dir.join("оригинал.png");
    let result = dir.join("готово.png");
    let im = Image {
        width: 2,
        height: 1,
        rgba: vec![0, 64, 255, 200, 255, 128, 0, 255],
    };
    png::save_new(&source, &im).unwrap();
    let old = fs::read(&source).unwrap();
    let loaded = png::load(&source).unwrap();
    let lut = Lut::parse("LUT_1D_SIZE 2\n1 1 1\n0 0 0\n").unwrap();
    let out = loaded.adjusted(Adjustments::default(), Some(&lut));
    assert_eq!(&out.rgba[..4], &[255, 191, 0, 200]);
    let half = loaded.adjusted(
        Adjustments {
            intensity: 0.5,
            ..Adjustments::default()
        },
        Some(&lut),
    );
    assert_eq!(&half.rgba[..4], &[128, 128, 128, 200]);
    png::save_new(&result, &out).unwrap();
    assert_eq!(png::load(&result).unwrap(), out);
    assert!(png::save_new(&source, &out).is_err());
    assert_eq!(fs::read(&source).unwrap(), old);
    fs::remove_dir_all(dir).unwrap();
}
