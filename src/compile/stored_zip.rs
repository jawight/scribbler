// ODF requires an uncompressed mimetype entry. This also serves as the
// uncompressed packaging route when the system ZIP command is unavailable.
use std::io;

pub(crate) fn write(entries: &[(String, Vec<u8>)]) -> io::Result<Vec<u8>> {
    let count = u16::try_from(entries.len()).map_err(too_large)?;
    let mut archive = Vec::new();
    let mut directory = Vec::new();
    for (name, data) in entries {
        let offset = size(archive.len())?;
        let length = size(data.len())?;
        let name_length = u16::try_from(name.len()).map_err(too_large)?;
        let checksum = crc32fast::hash(data);
        let mut header = Vec::new();
        short(&mut header, 20); // ZIP version needed
        short(&mut header, 1 << 11); // UTF-8 filenames
        short(&mut header, 0); // Stored
        short(&mut header, 0); // DOS time
        short(&mut header, 33); // DOS date, January 1, 1980
        long(&mut header, checksum);
        long(&mut header, length);
        long(&mut header, length);
        short(&mut header, name_length);
        short(&mut header, 0); // Extra field length

        long(&mut archive, 0x04034b50);
        archive.extend_from_slice(&header);
        archive.extend_from_slice(name.as_bytes());
        archive.extend_from_slice(data);

        long(&mut directory, 0x02014b50);
        short(&mut directory, 20); // Version made by
        directory.extend_from_slice(&header);
        short(&mut directory, 0); // File comment length
        short(&mut directory, 0); // Starting disk
        short(&mut directory, 0); // Internal attributes
        long(&mut directory, 0); // External attributes
        long(&mut directory, offset);
        directory.extend_from_slice(name.as_bytes());
    }
    let directory_offset = size(archive.len())?;
    let directory_length = size(directory.len())?;
    archive.extend_from_slice(&directory);
    long(&mut archive, 0x06054b50);
    short(&mut archive, 0); // This disk
    short(&mut archive, 0); // Disk with central directory
    short(&mut archive, count);
    short(&mut archive, count);
    long(&mut archive, directory_length);
    long(&mut archive, directory_offset);
    short(&mut archive, 0); // Archive comment length
    Ok(archive)
}

fn size(length: usize) -> io::Result<u32> {
    u32::try_from(length).map_err(too_large)
}

fn too_large(_: std::num::TryFromIntError) -> io::Error {
    io::Error::other("The document exceeds the uncompressed ZIP size limit.")
}

fn short(output: &mut Vec<u8>, value: u16) {
    output.extend_from_slice(&value.to_le_bytes());
}

fn long(output: &mut Vec<u8>, value: u32) {
    output.extend_from_slice(&value.to_le_bytes());
}
