//! cargo run -p pop-core --example mac_tile_dump -- <Original_data dir> <Mac image> <outdir>
//! Writes every image of VDUNGEON.DAT / VPALACE.DAT from both sources as <src>_<set>_<id>.rgba (u16 LE width, u16 height,
//! RGBA8 pixels, DOS size; the PC palette is the set's 200 / 360 resource, the Mac one its own), for a side-by-side contact sheet.
use pop_core::{dat::Dat, image, mac::Mac};

fn dump(src: &str, set: &str, d: &Dat, out: &str) {
    let pal = |id| d.get(id).filter(|r| r.len() < 1000).and_then(image::palette);
    for id in d.ids() {
        let r = d.get(id).unwrap();
        if r.len() < 1000 && image::palette(r).is_some() && (id == 200 || id == 360) {
            continue;
        }
        let Some(im) = image::decode(r) else { continue };
        let p = if set == "VPALACE" && (360..400).contains(&id) && src == "pc" { pal(360) } else { pal(200) };
        let Some(p) = p.or_else(|| pal(200)) else { continue };
        let mut o = (im.width as u16).to_le_bytes().to_vec();
        o.extend((im.height as u16).to_le_bytes());
        for &i in &im.pixels {
            let c = p.get(i as usize).copied().unwrap_or([255, 0, 255]);
            o.extend([c[0], c[1], c[2], if i == 0 { 0 } else { 255 }]);
        }
        std::fs::write(format!("{out}/{src}_{set}_{id}.rgba"), o).unwrap();
    }
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    std::fs::create_dir_all(&a[3]).unwrap();
    let files = Mac::open(&a[2]).unwrap().files();
    for set in ["VDUNGEON", "VPALACE"] {
        dump("pc", set, &Dat::open(format!("{}/{set}.DAT", a[1])).unwrap(), &a[3]);
        dump("mac", set, &Dat::from_bytes(files[&format!("{set}.DAT")].clone()).unwrap(), &a[3]);
    }
}
