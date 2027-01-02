//! The one file with everything of an exported game: see export.rs. It is encrypted, so that models, images,
//! sounds and code can't just be copied out of a game.
//!
//! Each game has a key of its own, made from a random number in its file and a text in this program. A
//! game has to be able to read its own files, so somebody who knows how this works can still get them out.
//! It keeps out everybody else.
//!
//! What gets smaller that way is compressed first, because nothing that is encrypted can be compressed
//! later, such as for a download.
//!
//! What is read for a scene is read through this module. It finds files of a game that plays, and all
//! others on the disk. Files are encrypted in pieces, so a sound can be played while it is read, and a
//! piece that was changed is noticed.

use std::{
    collections::HashMap,
    fs::File,
    io::{self, BufReader, ErrorKind, Read, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
    sync::{Arc, RwLock},
    time::SystemTime,
};

use aws_lc_rs::{
    aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey},
    hkdf::{HKDF_SHA256, Salt},
};
use flate2::{Compression, read::DeflateDecoder, write::DeflateEncoder};
use image::{ImageFormat, ImageReader};
use serde::{Deserialize, Serialize};
use symphonia::core::io::MediaSource;

/// Where the pieces of a file start, which can be compressed, counted from its own start. The last number is
/// its end.
type Starts = Arc<[u64]>;

/// The start of the file of a game. Change it when games are packed in another way.
const START: &[u8; 8] = b"MXPACK01";
/// So many bytes are encrypted together.
const PIECE: usize = 64 << 10;
/// What follows each piece, to notice changes.
const TAG: usize = 16;
pub const SALT: usize = 16;
/// The start, the salt, and where the list of files is.
const HEADER: usize = START.len() + SALT + 3 * 8;
const SECRET: &[u8] = b"Maximus keeps the files of games together";

/// The games that this program plays. Only tests have more than one.
static OPEN: RwLock<Vec<Arc<Pack>>> = RwLock::new(Vec::new());

fn broken(text: &str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, text)
}

/// For one file only, because its pieces are counted from the same start in each.
fn key_of(salt: &[u8; SALT]) -> LessSafeKey {
    let random = Salt::new(HKDF_SHA256, salt).extract(SECRET);
    let key = random.expand(&[b"files"], &AES_256_GCM);
    LessSafeKey::new(UnboundKey::from(key.expect("the length is right")))
}

pub fn new_salt() -> io::Result<[u8; SALT]> {
    let mut salt = [0; SALT];
    getrandom::fill(&mut salt).map_err(|error| io::Error::other(error.to_string()))?;
    Ok(salt)
}

/// Each piece has its own number, so no two are encrypted in the same way.
fn nonce(piece: u64) -> Nonce {
    let mut bytes = [0; NONCE_LEN];
    bytes[..8].copy_from_slice(&piece.to_le_bytes());
    Nonce::assume_unique_for_key(bytes)
}

/// Where something is in an encrypted file.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct Span {
    start: u64,
    /// The number of its first piece.
    piece: u64,
    /// How long it is when it isn't encrypted.
    length: u64,
}

impl Span {
    /// All of a file that has only this in it, after `start` bytes.
    pub fn whole(start: u64, length: u64) -> Self {
        let piece = 0;
        Self {
            start,
            piece,
            length,
        }
    }

    /// How many bytes it takes in the file if no piece is compressed.
    pub fn stored(&self) -> u64 {
        self.length + self.length.div_ceil(PIECE as u64) * TAG as u64
    }
}

/// Encrypts one thing after the other.
pub struct Sealer<W> {
    to: W,
    key: LessSafeKey,
    at: u64,
    pieces: u64,
}

impl<W: Write> Sealer<W> {
    /// Goes on in a file that has `at` bytes already.
    pub fn new(to: W, salt: &[u8; SALT], at: u64) -> Self {
        Self {
            to,
            key: key_of(salt),
            at,
            pieces: 0,
        }
    }

    /// `go_on` gets how many bytes were written since it was asked before, and stops it with `false`.
    pub fn add(&mut self, from: impl Read, go_on: &mut dyn FnMut(u64) -> bool) -> io::Result<Span> {
        self.add_pieces(from, go_on, &mut |_| Ok(()))
    }

    /// `change` can make each piece shorter before it is encrypted.
    fn add_pieces(
        &mut self,
        mut from: impl Read,
        go_on: &mut dyn FnMut(u64) -> bool,
        change: &mut dyn FnMut(&mut Vec<u8>) -> io::Result<()>,
    ) -> io::Result<Span> {
        let (start, piece) = (self.at, self.pieces);
        let mut length = 0;
        let mut bytes = Vec::with_capacity(PIECE + TAG);
        loop {
            bytes.clear();
            let read = from.by_ref().take(PIECE as u64).read_to_end(&mut bytes)?;
            if read == 0 {
                break;
            }
            change(&mut bytes)?;
            self.key
                .seal_in_place_append_tag(nonce(self.pieces), Aad::empty(), &mut bytes)
                .map_err(|_| broken("it can't be encrypted"))?;
            self.to.write_all(&bytes)?;
            self.pieces += 1;
            self.at += bytes.len() as u64;
            length += read as u64;
            if !go_on(read as u64) {
                return Err(io::Error::other("it was cancelled"));
            }
        }
        Ok(Span {
            start,
            piece,
            length,
        })
    }
}

/// Reads something that is encrypted, from any place in it on.
pub struct Sealed {
    file: Arc<File>,
    key: Arc<LessSafeKey>,
    span: Span,
    starts: Option<Starts>,
    at: u64,
    /// A piece that is readable, and its number in this span.
    known: Option<u64>,
    bytes: Vec<u8>,
}

impl Sealed {
    pub fn new(file: File, salt: &[u8; SALT], span: Span) -> Self {
        Self::with_key(Arc::new(file), Arc::new(key_of(salt)), span, None)
    }

    fn with_key(
        file: Arc<File>,
        key: Arc<LessSafeKey>,
        span: Span,
        starts: Option<Starts>,
    ) -> Self {
        Self {
            file,
            key,
            span,
            starts,
            at: 0,
            known: None,
            bytes: Vec::new(),
        }
    }

    fn open_piece(&mut self, number: u64) -> io::Result<()> {
        self.known = None;
        let left = self.span.length - number * PIECE as u64;
        let length = left.min(PIECE as u64) as usize;
        let (start, stored) = match &self.starts {
            Some(starts) => {
                let around = starts.get(number as usize..number as usize + 2);
                let [start, end] = *around.ok_or_else(|| broken("it is damaged"))? else {
                    unreachable!("there are two");
                };
                (start, (end - start) as usize)
            }
            None => (number * (PIECE + TAG) as u64, length + TAG),
        };
        self.bytes.resize(stored, 0);
        read_at(&self.file, &mut self.bytes, self.span.start + start)?;
        self.key
            .open_in_place(
                nonce(self.span.piece + number),
                Aad::empty(),
                &mut self.bytes,
            )
            .map_err(|_| broken("it is damaged"))?;
        self.bytes.truncate(stored - TAG);
        if self.bytes.len() < length {
            let mut whole = Vec::with_capacity(length);
            let mut smaller = DeflateDecoder::new(&self.bytes[..]).take(length as u64);
            smaller.read_to_end(&mut whole)?;
            self.bytes = whole;
        }
        if self.bytes.len() != length {
            return Err(broken("it is damaged"));
        }
        self.known = Some(number);
        Ok(())
    }
}

/// Reads from a place in a file that others read at the same time.
#[cfg(unix)]
fn read_at(file: &File, to: &mut [u8], at: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(file, to, at)
}

#[cfg(windows)]
fn read_at(file: &File, mut to: &mut [u8], mut at: u64) -> io::Result<()> {
    while !to.is_empty() {
        let read = std::os::windows::fs::FileExt::seek_read(file, to, at)?;
        if read == 0 {
            return Err(ErrorKind::UnexpectedEof.into());
        }
        to = &mut to[read..];
        at += read as u64;
    }
    Ok(())
}

/// Leaves a piece as it is if that saves little, as with pictures and most sounds.
fn compress(piece: &mut Vec<u8>) -> io::Result<()> {
    let mut smaller = DeflateEncoder::new(Vec::new(), Compression::default());
    smaller.write_all(piece)?;
    let smaller = smaller.finish()?;
    if smaller.len() < piece.len() / 20 * 19 {
        piece.clear();
        piece.extend(smaller);
    }
    Ok(())
}

impl Read for Sealed {
    fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
        if self.at >= self.span.length || to.is_empty() {
            return Ok(0);
        }
        let number = self.at / PIECE as u64;
        if self.known != Some(number) {
            self.open_piece(number)?;
        }
        let rest = &self.bytes[(self.at % PIECE as u64) as usize..];
        let length = rest.len().min(to.len());
        to[..length].copy_from_slice(&rest[..length]);
        self.at += length as u64;
        Ok(length)
    }
}

impl Seek for Sealed {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let at = match to {
            SeekFrom::Start(at) => Some(at),
            SeekFrom::End(by) => self.span.length.checked_add_signed(by),
            SeekFrom::Current(by) => self.at.checked_add_signed(by),
        };
        self.at = at.ok_or(ErrorKind::InvalidInput)?;
        Ok(self.at)
    }
}

/// Writes the file of a game.
pub struct Packer {
    sealer: Sealer<File>,
    salt: [u8; SALT],
    files: HashMap<String, Listed>,
}

/// A file in the list of a game.
#[derive(Serialize, Deserialize)]
struct Listed {
    span: Span,
    /// How long each piece is after it was compressed, or the same as before if that didn't help.
    pieces: Vec<u32>,
}

impl Packer {
    pub fn new(path: &Path) -> io::Result<Self> {
        let salt = new_salt()?;
        let mut file = File::create(path)?;
        file.write_all(&[0; HEADER])?;
        Ok(Self {
            sealer: Sealer::new(file, &salt, HEADER as u64),
            salt,
            files: HashMap::new(),
        })
    }

    /// `name` is its place in the folder of the game.
    pub fn add(
        &mut self,
        name: &Path,
        from: impl Read,
        go_on: &mut dyn FnMut(u64) -> bool,
    ) -> io::Result<()> {
        let mut pieces = Vec::new();
        let mut change = |piece: &mut Vec<u8>| {
            compress(piece)?;
            pieces.push(piece.len() as u32);
            Ok(())
        };
        let span = self.sealer.add_pieces(from, go_on, &mut change)?;
        self.files.insert(name_of(name), Listed { span, pieces });
        Ok(())
    }

    /// The start comes last, so that half a file is none.
    pub fn finish(mut self) -> io::Result<()> {
        let list = serde_json::to_vec(&self.files)?;
        let list = self.sealer.add(&list[..], &mut |_| true)?;
        let mut header = START.to_vec();
        header.extend(self.salt);
        for number in [list.start, list.piece, list.length] {
            header.extend(number.to_le_bytes());
        }
        let mut file = self.sealer.to;
        file.seek(SeekFrom::Start(0))?;
        file.write_all(&header)?;
        file.sync_all()
    }
}

/// The file of a game that plays.
struct Pack {
    /// The folder that its files seem to be in.
    folder: PathBuf,
    /// Stays open, because another export can replace it while the game plays.
    file: Arc<File>,
    changed: Option<SystemTime>,
    key: Arc<LessSafeKey>,
    files: HashMap<String, (Span, Starts)>,
}

impl Pack {
    fn open(path: &Path) -> io::Result<Self> {
        let path = std::path::absolute(path)?;
        let mut file = File::open(&path)?;
        let mut header = [0; HEADER];
        file.read_exact(&mut header)?;
        let (start, rest) = header.split_at(START.len());
        let (salt, rest) = rest.split_at(SALT);
        if start != START {
            return Err(broken("it isn't the file of a game"));
        }
        let (numbers, _) = rest.as_chunks();
        let [start, piece, length] = [0, 1, 2].map(|at| u64::from_le_bytes(numbers[at]));
        let about = file.metadata()?;
        let span = Span {
            start,
            piece,
            length,
        };
        // A file that was cut off or changed must not ask for more memory than there is.
        if length > about.len() || start > about.len() {
            return Err(broken("it is damaged"));
        }
        let key = Arc::new(key_of(salt.try_into().expect("it was split there")));
        let mut list = Vec::new();
        let file = Arc::new(file);
        Sealed::with_key(file.clone(), key.clone(), span, None).read_to_end(&mut list)?;
        let list: HashMap<String, Listed> = serde_json::from_slice(&list)?;
        let files = list.into_iter().map(|(name, Listed { span, pieces })| {
            let ends = pieces.iter().scan(0, |end, piece| {
                *end += u64::from(*piece) + TAG as u64;
                Some(*end)
            });
            (name, (span, std::iter::once(0).chain(ends).collect()))
        });
        Ok(Self {
            folder: path.parent().unwrap_or(Path::new("")).into(),
            file,
            changed: about.modified().ok(),
            key,
            files: files.collect(),
        })
    }
}

/// From now on, the files in it are found as if they were in the folder where it is.
pub fn mount(path: &Path) -> io::Result<()> {
    let pack = Pack::open(path)?;
    let mut open = OPEN.write().unwrap();
    open.retain(|other| other.folder != pack.folder);
    open.push(Arc::new(pack));
    Ok(())
}

/// The same for all systems, without `.` and `..`.
fn name_of(path: &Path) -> String {
    let mut parts: Vec<String> = Vec::new();
    for part in path.components() {
        match part {
            Component::ParentDir => drop(parts.pop()),
            Component::Normal(part) => parts.push(part.to_string_lossy().into()),
            _ => {}
        }
    }
    parts.join("/")
}

fn find(path: &Path) -> Option<(Arc<Pack>, Span, Starts)> {
    let open = OPEN.read().unwrap();
    open.iter().find_map(|pack| {
        let inside = path.strip_prefix(&pack.folder).ok()?;
        let (span, starts) = pack.files.get(&name_of(inside))?;
        Some((pack.clone(), *span, starts.clone()))
    })
}

/// A file of a game, or one on the disk.
pub enum Source {
    Disk(File),
    Packed(Sealed),
}

impl Read for Source {
    fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Disk(file) => file.read(to),
            Self::Packed(file) => file.read(to),
        }
    }
}

impl Seek for Source {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        match self {
            Self::Disk(file) => file.seek(to),
            Self::Packed(file) => file.seek(to),
        }
    }
}

impl MediaSource for Source {
    fn is_seekable(&self) -> bool {
        match self {
            Self::Disk(file) => file.is_seekable(),
            Self::Packed(_) => true,
        }
    }

    fn byte_len(&self) -> Option<u64> {
        match self {
            Self::Disk(file) => file.byte_len(),
            Self::Packed(file) => Some(file.span.length),
        }
    }
}

pub fn open(path: &Path) -> io::Result<Source> {
    Ok(match find(path) {
        Some((pack, span, starts)) => {
            let (file, key) = (pack.file.clone(), pack.key.clone());
            Source::Packed(Sealed::with_key(file, key, span, Some(starts)))
        }
        None => Source::Disk(File::open(path)?),
    })
}

pub fn read(path: &Path) -> io::Result<Vec<u8>> {
    let Some((_, span, _)) = find(path) else {
        return std::fs::read(path);
    };
    let mut bytes = Vec::with_capacity(span.length as usize);
    open(path)?.read_to_end(&mut bytes)?;
    Ok(bytes)
}

pub fn read_to_string(path: &Path) -> io::Result<String> {
    String::from_utf8(read(path)?).map_err(|error| io::Error::new(ErrorKind::InvalidData, error))
}

pub fn is_file(path: &Path) -> bool {
    find(path).is_some() || path.is_file()
}

/// When a file was changed, or nothing if there is none.
pub fn changed(path: &Path) -> Option<SystemTime> {
    match find(path) {
        Some((pack, ..)) => pack.changed,
        None => path.metadata().and_then(|data| data.modified()).ok(),
    }
}

/// Like `ImageReader::open`.
pub fn image(path: &Path) -> io::Result<ImageReader<BufReader<Source>>> {
    let mut reader = ImageReader::new(BufReader::new(open(path)?));
    if let Ok(format) = ImageFormat::from_path(path) {
        reader.set_format(format);
    }
    Ok(reader)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("maximus-{name}-{}", std::process::id()));
        fs::remove_dir_all(&folder).ok();
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn files_come_out_as_they_went_in_and_cant_be_read_without() {
        let folder = folder("packed");
        let path = folder.join("game.pack");
        let content = |length: usize| -> Vec<u8> {
            let text = b"a wall of stone ".iter().cycle().enumerate();
            let text = text.map(|(at, letter)| letter ^ (at / 4096) as u8);
            text.take(length).collect()
        };
        let lengths = [0, 1, PIECE - 1, PIECE, PIECE + 1, 3 * PIECE + 7];
        let mut packer = Packer::new(&path).unwrap();
        let mut written = 0;
        for length in lengths {
            let name = format!("files/{length}/wall.txt");
            let mut go_on = |bytes| {
                written += bytes;
                true
            };
            packer
                .add(Path::new(&name), &content(length)[..], &mut go_on)
                .unwrap();
        }
        packer.finish().unwrap();
        assert_eq!(written, lengths.iter().sum::<usize>() as u64);
        let stored = fs::read(&path).unwrap();
        assert!(stored.len() < written as usize / 4);
        let has = |text: &[u8]| stored.windows(text.len()).any(|part| part == text);
        assert!(!has(b"wall of stone") && !has(b"wall.txt"));

        mount(&path).unwrap();
        for length in lengths {
            let place = folder.join(format!("files/other/../{length}/./wall.txt"));
            assert!(is_file(&place) && !place.is_file());
            assert!(read(&place).unwrap() == content(length), "{length}");
            assert_eq!(changed(&place), changed(&path));
        }
        let place = folder.join(format!("files/{}/wall.txt", lengths[5]));
        let mut file = open(&place).unwrap();
        let all = content(lengths[5]);
        for at in [2 * PIECE + 5, 3, PIECE - 2, lengths[5] - 4] {
            file.seek(SeekFrom::Start(at as u64)).unwrap();
            let mut four = [0; 4];
            file.read_exact(&mut four).unwrap();
            assert_eq!(four, all[at..at + 4]);
        }
        assert_eq!(file.seek(SeekFrom::End(5)).unwrap(), lengths[5] as u64 + 5);
        assert_eq!(file.read(&mut [0; 4]).unwrap(), 0);
        assert!(file.seek(SeekFrom::Start(0)).is_ok() && file.seek(SeekFrom::Current(-1)).is_err());

        // Another export can take its place while the game plays. Windows doesn't allow that.
        if cfg!(unix) {
            fs::remove_file(&path).unwrap();
            fs::write(&path, "another").unwrap();
            assert!(read(&place).unwrap() == all);
        }

        // Others are still on the disk.
        fs::write(folder.join("beside.txt"), "beside").unwrap();
        assert_eq!(
            read_to_string(&folder.join("beside.txt")).unwrap(),
            "beside"
        );
        assert!(!is_file(&folder.join("files/none.txt")));
        assert!(read(&folder.join("files/none.txt")).is_err());
        drop(file);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_damaged_file_is_noticed() {
        let folder = folder("damaged");
        let path = folder.join("game.pack");
        let mut packer = Packer::new(&path).unwrap();
        packer
            .add(Path::new("a"), &[7; 100][..], &mut |_| true)
            .unwrap();
        packer.finish().unwrap();
        let whole = fs::read(&path).unwrap();
        let mut changed = whole.clone();
        changed[HEADER + 1] ^= 1;
        fs::write(&path, &changed).unwrap();
        mount(&path).unwrap();
        let error = read(&folder.join("a")).unwrap_err();
        assert!(error.to_string().contains("damaged"), "{error}");
        for other in [
            &whole[..whole.len() - 1],
            &whole[..HEADER - 1],
            &[1; 200],
            &[whole[..24].to_vec(), vec![255; 200]].concat(),
        ] {
            fs::write(&path, other).unwrap();
            assert!(mount(&path).is_err());
        }
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn two_games_are_never_encrypted_alike() {
        let folder = folder("alike");
        let stored = ["a", "b"].map(|name| {
            let path = folder.join(name);
            let mut packer = Packer::new(&path).unwrap();
            packer
                .add(Path::new("a"), &[7; 100][..], &mut |_| true)
                .unwrap();
            packer.finish().unwrap();
            fs::read(path).unwrap()[HEADER..HEADER + 100].to_vec()
        });
        assert!(stored[0] != stored[1]);
        fs::remove_dir_all(folder).unwrap();
    }

    /// Everything that reads files for a scene has to ask this module.
    #[test]
    fn every_kind_of_file_is_read_from_a_game() {
        use crate::{
            environment::Environment, material_values::Heights, model::Model, speakers::Facts,
        };
        let from = folder("kinds-from");
        let templates = Path::new("assets/templates/files");
        for name in ["soldier.glb", "meadow.hdr"] {
            fs::copy(templates.join(name), from.join(name)).unwrap();
        }
        fs::write(from.join("square.fbx"), crate::model::tests::FBX_SQUARE).unwrap();
        let picture = image::RgbaImage::from_fn(64, 64, |x, y| [x as u8, y as u8, 90, 255].into());
        for name in ["b.png", "c.tga"] {
            picture.save(from.join(name)).unwrap();
        }
        let gltf = crate::model::tests::write_square("kinds-square", [0, 1, 2, 0, 2, 3]);
        for file in fs::read_dir(gltf.parent().unwrap()).unwrap().flatten() {
            fs::copy(file.path(), from.join(file.file_name())).unwrap();
        }
        let samples: Vec<u8> = (0..90_000_i32)
            .flat_map(|at| ((at * 300 % 20_000) as i16).to_le_bytes())
            .collect();
        let mut wav = b"RIFF".to_vec();
        wav.extend((samples.len() as u32 + 36).to_le_bytes());
        wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\xbb\0\0\0\x77\x01\0\x02\0\x10\0data");
        wav.extend((samples.len() as u32).to_le_bytes());
        wav.extend(samples);
        fs::write(from.join("hum.wav"), wav).unwrap();

        let to = folder("kinds-to");
        let mut packer = Packer::new(&to.join("game.pack")).unwrap();
        for file in fs::read_dir(&from).unwrap().flatten() {
            let name = file.file_name();
            let content = File::open(file.path()).unwrap();
            packer
                .add(Path::new(&name), content, &mut |_| true)
                .unwrap();
        }
        packer.finish().unwrap();
        mount(&to.join("game.pack")).unwrap();

        for name in ["soldier.glb", "square.gltf", "square.fbx"] {
            let [disk, packed] = [&from, &to].map(|folder| {
                let model = Model::open(&folder.join(name), None).unwrap();
                let images = model.images.iter().map(|image| image.levels.clone());
                (images.collect::<Vec<_>>(), model.pieces.len(), model.notes)
            });
            assert!(!disk.0.is_empty() && disk == packed, "{name}");
        }
        let [disk, packed] = [&from, &to].map(|folder| {
            let sky = Environment::open(&folder.join("meadow.hdr")).unwrap();
            let images = ["b.png", "c.tga"].map(|name| {
                let read = image(&folder.join(name)).unwrap().decode().unwrap();
                (read, Heights::open(&folder.join(name)).is_some())
            });
            let sound = Facts::read(&folder.join("hum.wav")).unwrap();
            (sky.levels, images, sound)
        });
        assert!(disk == packed);
        for folder in [&from, &to, gltf.parent().unwrap()] {
            fs::remove_dir_all(folder).unwrap();
        }
    }
}
