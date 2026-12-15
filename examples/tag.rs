//! Writes title, artist, album and a cover picture into a music file.
//! Usage: cargo run --example tag -- <song> <title> <artist> <album> <cover.jpg>

use lofty::config::WriteOptions;
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::prelude::*;
use lofty::tag::Tag;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() != 6 {
        eprintln!("usage: tag <song> <title> <artist> <album> <cover.jpg>");
        std::process::exit(2);
    }
    let mut file = lofty::read_from_path(&a[1]).expect("read song");
    if file.primary_tag().is_none() {
        let tt = file.primary_tag_type();
        file.insert_tag(Tag::new(tt));
    }
    let tag = file.primary_tag_mut().unwrap();
    tag.set_title(a[2].clone());
    tag.set_artist(a[3].clone());
    tag.set_album(a[4].clone());
    while !tag.pictures().is_empty() {
        tag.remove_picture(0);
    }
    let data = std::fs::read(&a[5]).expect("read cover");
    tag.push_picture(Picture::new_unchecked(PictureType::CoverFront, Some(MimeType::Jpeg), None, data));
    file.save_to_path(&a[1], WriteOptions::default()).expect("save");
    println!("tagged {}", a[1]);
}
