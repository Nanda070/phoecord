//! Dev probe (not committed): `probe <exe> source <suffix>` lists the functions that load a source path.
use phoecord_sigs::{file::BinaryFile, index::Index};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let bytes = std::fs::read(&a[1]).unwrap();
    let parsed = BinaryFile::parse(&a[1], &bytes).unwrap();
    let image = parsed.image();
    let isa = parsed.desktop_isa().unwrap();
    let ix = Index::new(image, isa);
    match a[2].as_str() {
        "source" => {
            for f in ix.source(&a[3]).iter() {
                println!("{:#x} {:#x} size {:#x}", f.start, f.end, f.end - f.start);
            }
        }
        "text" => {
            for f in ix.literal(a[3].as_bytes()).iter() {
                println!("{:#x} {:#x} size {:#x}", f.start, f.end, f.end - f.start);
            }
        }
        "tweaks" => {
            let (_, t) = phoecord_sigs::check::desktop(image, &ix);
            let w = &t.tweaks;
            println!("status_shape {:?}", w.status_shape);
            println!("onboarding {:?}", w.onboarding_delay);
            println!("round_down {:?}", w.round_down);
            println!("settings_fade {:?}", w.settings_fade);
        }
        _ => {}
    }
}
