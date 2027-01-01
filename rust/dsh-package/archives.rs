//! Shared by the standalone plugin and the pinned Bridge build. Callers select
//! the eight source files explicitly, including their own distribution manifest.
use flate2::{Compression, write::GzEncoder};
use std::{
    fs::File,
    io::{self, Write},
};
use zip::{ZipWriter, write::SimpleFileOptions};

pub fn write_archives(zip_file: File, tgz_file: File, files: &[(&str, Vec<u8>)]) -> io::Result<()> {
    let mut zip = ZipWriter::new(zip_file);
    let options = SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .last_modified_time(zip::DateTime::default())
        .unix_permissions(0o644);
    let mut tar = tar::Builder::new(GzEncoder::new(tgz_file, Compression::default()));
    for (name, data) in files {
        zip.start_file(format!("dsh-codex-mobile-bridge/{name}"), options)?;
        zip.write_all(data)?;
        let mut header = tar::Header::new_ustar();
        header.set_mode(0o644);
        header.set_mtime(0);
        header.set_size(data.len() as u64);
        tar.append_data(&mut header, format!("package/{name}"), &data[..])?;
    }
    zip.finish()?;
    tar.into_inner()?.finish()?;
    Ok(())
}
