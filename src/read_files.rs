//! Models, images and HDRIs that were read from files. They stay in memory for a while after the scene
//! that needs them is closed, because reading a large model takes seconds.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::SystemTime,
};

use glam::Vec3;

use crate::{
    document::{Object, Shape, outer_points},
    environment::Environment,
    memory,
    mesh::Mesh,
    model::{Image, Model},
    scene::Material,
    skeleton::{Animation, Rig},
    texture_cache::TextureCache,
};

/// How large images are at most in pictures of materials.
const SMALL_IMAGE: u32 = 512;
/// The most bytes that is kept for other scenes, where nobody knows how much memory there is.
const USUAL_MOST: u64 = 1 << 30;
/// The part of the computer's memory that is kept for other scenes at most.
const PART_OF_MEMORY: u64 = 8;
/// The most files that are read at the same time. Each needs room for all its pixels.
const MOST_AT_ONCE: usize = 8;
/// The same for models, which can have many images each.
const MOST_MODELS_AT_ONCE: usize = 3;

/// Does the work for all items at the same time, as far as the processor can. The results are in the
/// order of the items.
pub fn in_parallel<T: Send, R: Send>(
    items: Vec<T>,
    most: usize,
    work: impl Fn(T) -> R + Sync,
) -> Vec<R> {
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    let threads = cores.min(most).min(items.len());
    if threads < 2 {
        return items.into_iter().map(work).collect();
    }
    let waiting = Mutex::new(items.into_iter().enumerate());
    let next = || waiting.lock().unwrap().next();
    let mut done: Vec<_> = std::thread::scope(|scope| {
        let worker = || {
            let mut done = Vec::new();
            while let Some((place, item)) = next() {
                done.push((place, work(item)));
            }
            done
        };
        let threads: Vec<_> = (0..threads).map(|_| scope.spawn(worker)).collect();
        let results = threads.into_iter().map(|thread| thread.join().unwrap());
        results.flatten().collect()
    });
    done.sort_unstable_by_key(|(place, _)| *place);
    done.into_iter().map(|(_, result)| result).collect()
}

/// When a file was changed, or nothing if there is none.
fn changed(path: &Path) -> Option<SystemTime> {
    path.metadata().and_then(|data| data.modified()).ok()
}

/// A file as it was when it was read.
#[derive(Clone, PartialEq, Debug)]
pub struct Stamp(PathBuf, Option<SystemTime>);

impl Stamp {
    pub fn of(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let changed = changed(&path);
        Self(path, changed)
    }

    pub fn is_current(&self) -> bool {
        changed(&self.0) == self.1
    }

    pub fn path(self) -> PathBuf {
        self.0
    }
}

/// How a shape or a piece of a model looks.
#[derive(Clone)]
pub struct Look {
    /// Places in a list of meshes, each with its own material if it is from a model.
    pub meshes: Vec<(usize, Option<Material>)>,
    pub corners: [Vec3; 2],
    /// The points that can be at its edge, wherever it is seen from.
    pub outer_points: Vec<Vec3>,
}

impl Look {
    pub fn new(meshes: Vec<(usize, Option<Material>)>, all: &[Arc<Mesh>]) -> Self {
        let start = [Vec3::INFINITY, Vec3::NEG_INFINITY];
        let parts = || meshes.iter().map(|&(mesh, _)| &all[mesh]);
        Self {
            corners: parts().fold(start, |[low, high], mesh| {
                let corners = mesh.corners();
                [low.min(corners[0]), high.max(corners[1])]
            }),
            outer_points: outer_points(parts().flat_map(|mesh| mesh.own_vertices())),
            meshes,
        }
    }

    /// The same in lists where its meshes start at this place and its images are at these.
    fn moved(&self, first_mesh: usize, images: &[usize]) -> Self {
        let mut moved = self.clone();
        for (mesh, material) in &mut moved.meshes {
            *mesh += first_mesh;
            if let Some(material) = material {
                material.images = material.images.moved(images);
            }
        }
        moved
    }
}

#[derive(Clone)]
pub struct LoadedPiece {
    pub name: String,
    pub position: Vec3,
    pub coarser: bool,
    pub look: Look,
    /// What moves it, if it has bones or parts that move.
    pub rig: Option<Arc<Rig>>,
}

/// A model, ready to be drawn. Its pieces refer to its own meshes and images.
pub struct ReadModel {
    pub pieces: Vec<LoadedPiece>,
    pub meshes: Vec<Arc<Mesh>>,
    pub images: Vec<Arc<Image>>,
    pub animations: Vec<Arc<Animation>>,
    /// What the file has that is not shown.
    pub notes: Vec<&'static str>,
    /// To notice when it, or an image that it uses, is exported again.
    files: Vec<Stamp>,
}

impl ReadModel {
    fn open(path: &Path, cache: Option<&TextureCache>) -> Result<Self, String> {
        let own = Stamp::of(path);
        let model = Model::open(path, cache)?;
        let mut meshes = Vec::new();
        let mut pieces = Vec::new();
        for piece in model.pieces {
            let mut parts = Vec::new();
            for (mesh, material) in piece.parts {
                parts.push((meshes.len(), Some(material)));
                meshes.push(mesh);
            }
            pieces.push((piece.name, piece.position, piece.coarser, piece.rig, parts));
        }
        let meshes = in_parallel(meshes, usize::MAX, |mesh| Arc::new(mesh.with_lods()));
        let look = |(name, position, coarser, rig, parts)| LoadedPiece {
            name,
            position,
            coarser,
            look: Look::new(parts, &meshes),
            rig,
        };
        Ok(Self {
            pieces: in_parallel(pieces, usize::MAX, look),
            meshes,
            images: model.images,
            animations: model.animations,
            notes: model.notes,
            files: [vec![own], model.files].concat(),
        })
    }

    pub fn is_current(&self) -> bool {
        self.files.iter().all(Stamp::is_current)
    }

    /// Its pieces for lists where its meshes start at this place and its images are at these.
    pub fn pieces_at(&self, first_mesh: usize, images: &[usize]) -> Vec<LoadedPiece> {
        let moved = |piece: &LoadedPiece| LoadedPiece {
            look: piece.look.moved(first_mesh, images),
            ..piece.clone()
        };
        self.pieces.iter().map(moved).collect()
    }

    /// The pieces that are seen, each with its place in the list. The others are simpler versions.
    pub fn shown(&self) -> impl Iterator<Item = (usize, &LoadedPiece)> {
        let pieces = self.pieces.iter().enumerate();
        pieces.filter(|(_, piece)| !piece.coarser)
    }

    /// An object for each of them, placed as in the file, which is at `path`.
    pub fn objects(&self, path: &Path) -> Vec<Object> {
        let file_name = path.file_stem().unwrap_or_default().to_string_lossy();
        let objects = self.shown().map(|(number, piece)| Object {
            name: match piece.name.trim() {
                "" => file_name.clone().into_owned(),
                _ => piece.name.clone(),
            },
            model: Some(path.into()),
            piece: number,
            position: piece.position,
            ..Object::new(Shape::Model)
        });
        objects.collect()
    }

    fn bytes(&self) -> u64 {
        let meshes = self.meshes.iter().flat_map(|mesh| {
            let [vertices, indices] = mesh.bytes();
            let shapes = mesh
                .shapes
                .iter()
                .map(|shape| size_of_val(&shape.moves[..]));
            let skin = (size_of_val(&mesh.skin[..]) + shapes.sum::<usize>()) as u64;
            [vertices, indices, size_of_val(&mesh.uvs[..]) as u64, skin]
        });
        let images = self.images.iter().map(|image| image.bytes());
        let animations = self.animations.iter().map(|animation| animation.bytes());
        meshes.chain(images).chain(animations).sum()
    }
}

/// An image that materials use.
#[derive(Clone)]
pub struct ReadImage {
    pub image: Arc<Image>,
    /// The same, but small, for pictures of materials.
    pub small: Arc<Image>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Kind {
    Model,
    Image,
    Sky,
}

#[derive(Clone)]
enum Content {
    Model(Arc<ReadModel>),
    Image(Stamp, ReadImage),
    Sky(Stamp, Arc<Environment>),
}

impl Content {
    fn read(kind: Kind, path: &Path, cache: Option<&TextureCache>) -> Result<Self, String> {
        let stamp = Stamp::of(path);
        Ok(match kind {
            Kind::Model => Self::Model(Arc::new(ReadModel::open(path, cache)?)),
            Kind::Image => {
                let image = Arc::new(Image::open(path, cache)?);
                let small = Arc::new(image.at_most(SMALL_IMAGE));
                Self::Image(stamp, ReadImage { image, small })
            }
            Kind::Sky => Self::Sky(stamp, Arc::new(Environment::open(path)?)),
        })
    }

    fn is_current(&self) -> bool {
        match self {
            Self::Model(model) => model.is_current(),
            Self::Image(stamp, _) | Self::Sky(stamp, _) => stamp.is_current(),
        }
    }

    fn bytes(&self) -> u64 {
        match self {
            Self::Model(model) => model.bytes(),
            Self::Image(_, ReadImage { image, small }) => image.bytes() + small.bytes(),
            Self::Sky(_, sky) => sky
                .levels
                .iter()
                .map(|level| size_of_val(&level[..]) as u64)
                .sum(),
        }
    }
}

struct Kept {
    content: Content,
    /// The number of the last scene that needed it.
    used: u64,
}

/// The files that scenes need.
#[derive(Default)]
pub struct Files<'a> {
    pub models: Vec<&'a Path>,
    /// Models that only their animations are used of.
    pub animations: Vec<&'a Path>,
    pub images: Vec<&'a Path>,
    pub skies: Vec<&'a Path>,
}

/// All that was read, for the open scene and for others.
pub struct ReadFiles {
    kept: HashMap<(Kind, PathBuf), Kept>,
    /// Counts the scenes that were opened.
    scene: u64,
    /// The most bytes that are kept for scenes that aren't open.
    most: u64,
}

impl ReadFiles {
    pub fn new() -> Self {
        Self {
            kept: HashMap::new(),
            scene: 0,
            most: memory::of_this_computer().map_or(USUAL_MOST, |all| all / PART_OF_MEMORY),
        }
    }

    /// Reads what a scene needs and isn't known, many files at the same time. What is asked for from
    /// now on is for this scene. What can't be read is left out.
    pub fn open_scene(&mut self, files: Files, cache: Option<&TextureCache>) {
        self.scene += 1;
        let kinds = [
            (Kind::Model, files.models),
            (Kind::Model, files.animations),
            (Kind::Image, files.images),
            (Kind::Sky, files.skies),
        ];
        let mut unknown = Vec::new();
        for (kind, paths) in kinds {
            for path in paths {
                let key = (kind, path.to_owned());
                match self.kept.get_mut(&key) {
                    Some(kept) if kept.content.is_current() => kept.used = self.scene,
                    _ if unknown.contains(&key) => {}
                    _ => unknown.push(key),
                }
            }
        }
        // First, so that there is room for the others.
        self.tidy();
        let read = |(kind, path): (Kind, PathBuf)| {
            let content = Content::read(kind, &path, cache);
            ((kind, path), content)
        };
        let (models, others) = unknown
            .into_iter()
            .partition(|(kind, _)| *kind == Kind::Model);
        let models = in_parallel(models, MOST_MODELS_AT_ONCE, read);
        let others = in_parallel(others, MOST_AT_ONCE, read);
        for (key, content) in models.into_iter().chain(others) {
            if let Ok(content) = content {
                let used = self.scene;
                self.kept.insert(key, Kept { content, used });
            }
        }
    }

    /// Forgets all that the open scene doesn't need.
    pub fn forget_others(&mut self) {
        self.kept.retain(|_, kept| kept.used == self.scene);
    }

    /// Forgets what wasn't needed for the longest time, if it is too much.
    fn tidy(&mut self) {
        let mut others: Vec<_> = (self.kept.iter())
            .filter(|(_, kept)| kept.used != self.scene)
            .map(|(key, kept)| (kept.used, kept.content.bytes(), key.clone()))
            .collect();
        others.sort_unstable_by_key(|(used, bytes, _)| (*used, *bytes));
        let mut bytes: u64 = others.iter().map(|(_, bytes, _)| bytes).sum();
        for (_, size, key) in others {
            if bytes <= self.most {
                break;
            }
            self.kept.remove(&key);
            bytes -= size;
        }
    }

    fn get(
        &mut self,
        kind: Kind,
        path: &Path,
        cache: Option<&TextureCache>,
    ) -> Result<Content, String> {
        let key = (kind, path.to_owned());
        if let Some(kept) = self.kept.get_mut(&key)
            && kept.content.is_current()
        {
            kept.used = self.scene;
            return Ok(kept.content.clone());
        }
        let content = Content::read(kind, path, cache)?;
        let used = self.scene;
        let kept = Kept {
            content: content.clone(),
            used,
        };
        self.kept.insert(key, kept);
        Ok(content)
    }

    pub fn model(
        &mut self,
        path: &Path,
        cache: Option<&TextureCache>,
    ) -> Result<Arc<ReadModel>, String> {
        match self.get(Kind::Model, path, cache)? {
            Content::Model(model) => Ok(model),
            _ => unreachable!("kept as a model"),
        }
    }

    pub fn image(
        &mut self,
        path: &Path,
        cache: Option<&TextureCache>,
    ) -> Result<ReadImage, String> {
        match self.get(Kind::Image, path, cache)? {
            Content::Image(_, image) => Ok(image),
            _ => unreachable!("kept as an image"),
        }
    }

    pub fn sky(&mut self, path: &Path) -> Result<Arc<Environment>, String> {
        match self.get(Kind::Sky, path, None)? {
            Content::Sky(_, sky) => Ok(sky),
            _ => unreachable!("kept as a sky"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::write_square;
    use std::{fs, time::Duration};

    fn open(files: &mut ReadFiles, models: &[&Path], images: &[&Path]) {
        let wanted = Files {
            models: models.to_vec(),
            animations: Vec::new(),
            images: images.to_vec(),
            skies: Vec::new(),
        };
        files.open_scene(wanted, None);
    }

    fn touch(path: &Path) {
        let later = SystemTime::now() + Duration::from_secs(9);
        let file = fs::File::options().append(true).open(path).unwrap();
        file.set_modified(later).unwrap();
    }

    #[test]
    fn results_keep_their_order() {
        let results = in_parallel((0..100).collect(), 7, |number| number * 2);
        assert!(results == (0..100).map(|number| number * 2).collect::<Vec<_>>());
        assert!(in_parallel(Vec::<u8>::new(), 7, |number| number).is_empty());
    }

    #[test]
    fn files_are_read_again_only_when_they_changed() {
        let path = write_square("read-again", [0, 1, 2, 0, 2, 3]);
        let image = path.with_file_name("a.png");
        let mut files = ReadFiles::new();
        open(&mut files, &[&path], &[&image]);
        let first = files.model(&path, None).unwrap();
        let picture = files.image(&image, None).unwrap().image;
        // Another scene, and back.
        open(&mut files, &[], &[]);
        open(&mut files, &[&path], &[&image]);
        assert!(Arc::ptr_eq(&first, &files.model(&path, None).unwrap()));
        let again = files.image(&image, None).unwrap().image;
        assert!(Arc::ptr_eq(&picture, &again));
        // The model has this image on it.
        touch(&image);
        open(&mut files, &[&path], &[&image]);
        let second = files.model(&path, None).unwrap();
        assert!(!Arc::ptr_eq(&first, &second));
        let again = files.image(&image, None).unwrap().image;
        assert!(!Arc::ptr_eq(&picture, &again));
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
        // It would not be found any more.
        assert!(files.model(&path, None).is_err());
    }

    #[test]
    fn what_was_not_needed_for_longest_goes_first() {
        let paths = ["old", "new", "open"].map(|name| write_square(name, [0, 1, 2, 0, 2, 3]));
        let mut files = ReadFiles::new();
        for path in &paths {
            open(&mut files, &[path], &[]);
        }
        let knows = |files: &ReadFiles| {
            let key = |path: &PathBuf| (Kind::Model, path.clone());
            paths
                .each_ref()
                .map(|path| files.kept.contains_key(&key(path)))
        };
        assert_eq!(knows(&files), [true; 3]);
        files.most = files.model(&paths[1], None).unwrap().bytes();
        open(&mut files, &[&paths[2]], &[]);
        assert_eq!(knows(&files), [false, true, true]);
        files.most = 0;
        open(&mut files, &[&paths[2]], &[]);
        assert_eq!(knows(&files), [false, false, true]);
        files.most = u64::MAX;
        open(&mut files, &[&paths[1]], &[]);
        assert_eq!(knows(&files), [false, true, true]);
        files.forget_others();
        assert_eq!(knows(&files), [false, true, false]);
        for path in &paths {
            fs::remove_dir_all(path.parent().unwrap()).unwrap();
        }
    }
}
