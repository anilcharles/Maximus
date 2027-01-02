//! What the nodes of a material give at many points of a surface, worked out on the processor.
//!
//! The graphics card does the same for every pixel, with the code of material_graph.rs and
//! graph.wgsl. Whatever changes there has to change here too.

use std::{collections::HashMap, f32::consts::PI, path::Path, sync::Arc};

use glam::{IVec3, Mat3, Mat4, Vec2, Vec3, Vec3Swizzles, Vec4, Vec4Swizzles, ivec3, vec2, vec3};

use crate::material_graph::{
    BLENDS, Free, Graph, Info, Input, Kind, Node, READINGS, SPACES, Value,
};

/// The points of a surface, in the scene.
pub struct Points<'a> {
    pub uvs: &'a [Vec2],
    pub places: &'a [Vec3],
    pub normals: &'a [Vec3],
    /// The transform of the object.
    pub object: Mat4,
    /// Some points beside each other, to know how far apart they are.
    pub pairs: &'a [[u32; 2]],
}

/// An image with all of its 16 bits, if it has them. In steps of 8 bits, slopes would be stairs.
pub struct Heights {
    /// The first is the largest. Each one after it is half as large.
    levels: Vec<Vec<[u16; 4]>>,
}

/// More would only be needed with more triangles than an object can have.
const LARGEST: u32 = 2048;

impl Heights {
    pub fn open(path: &Path) -> Option<Self> {
        let reader = image::ImageReader::open(path).ok()?;
        let image = reader.with_guessed_format().ok()?.decode().ok()?;
        let size = image.width().max(image.height()).next_power_of_two();
        let size = size.min(LARGEST);
        let filter = image::imageops::FilterType::Triangle;
        let image = image.resize_exact(size, size, filter).into_rgba16();
        Some(Self::new(image.pixels().map(|pixel| pixel.0).collect()))
    }

    /// From the pixels of a square whose side is a power of two.
    pub fn new(pixels: Vec<[u16; 4]>) -> Self {
        let mut size = pixels.len().isqrt();
        let mut levels = vec![pixels];
        while size > 1 {
            let last = &levels[levels.len() - 1];
            let half = size / 2;
            let next = (0..half * half).map(|index| {
                let first = index / half * 2 * size + index % half * 2;
                let four = [first, first + 1, first + size, first + size + 1];
                std::array::from_fn(|channel| {
                    let sum: u32 = four.iter().map(|&at| u32::from(last[at][channel])).sum();
                    (sum / 4) as u16
                })
            });
            let next = next.collect();
            levels.push(next);
            size = half;
        }
        Self { levels }
    }

    /// The level whose pixels are as far apart as the points that read it.
    fn level(&self, apart: f32) -> usize {
        let size = (1 << (self.levels.len() - 1)) as f32;
        let level = (apart * size).max(1.0).log2().round() as usize;
        level.min(self.levels.len() - 1)
    }

    /// Between its pixels it changes evenly, and it repeats.
    fn read(&self, level: usize, uv: Vec2) -> Vec4 {
        let pixels = &self.levels[level];
        let size = 1 << (self.levels.len() - 1 - level);
        let place = uv.fract_gl() * size as f32 - 0.5;
        let (corner, part) = (place.floor(), place.fract_gl());
        let pixel = |x: i32, y: i32| {
            let [x, y] = [corner.x as i32 + x, corner.y as i32 + y].map(|at| at.rem_euclid(size));
            Vec4::from(pixels[(y * size + x) as usize].map(|value| f32::from(value) / 65535.0))
        };
        let above = pixel(0, 0).lerp(pixel(1, 0), part.x);
        above.lerp(pixel(0, 1).lerp(pixel(1, 1), part.x), part.y)
    }
}

/// A value for every point. One that is the same in all four parts if `width` is 1.
struct Column {
    width: u8,
    values: Vec<Vec4>,
}

/// Works out nodes for many points at once, each node only once.
struct Evaluator<'a> {
    graph: &'a Graph,
    points: &'a Points<'a>,
    images: &'a dyn Fn(u32) -> Option<Arc<Heights>>,
    known: HashMap<u32, Arc<Column>>,
}

/// What reaches an input of the Material node that takes one number, at every point. None if
/// nothing is connected, or something is wrong.
pub fn evaluate(
    graph: &Graph,
    input: &str,
    points: &Points,
    images: &dyn Fn(u32) -> Option<Arc<Heights>>,
) -> Option<Vec<f32>> {
    // Loops and wires that don't fit are found there.
    if graph
        .check()
        .problems
        .iter()
        .any(|problem| problem.is_error)
    {
        return None;
    }
    let main = graph.main();
    graph.wire_to(main.id, input)?;
    let mut evaluator = Evaluator {
        graph,
        points,
        images,
        known: HashMap::new(),
    };
    let found = evaluator.input(main, main.kind.info().input(input)?)?;
    let finite = |value: &Vec4| if value.x.is_finite() { value.x } else { 0.0 };
    Some(found.values.iter().map(finite).collect())
}

/// What moves the surface where nothing else is known, for tests.
#[cfg(test)]
pub fn first_value(graph: &Graph) -> f32 {
    let points = Points {
        uvs: &[Vec2::ZERO],
        places: &[Vec3::ZERO],
        normals: &[Vec3::Y],
        object: glam::Mat4::IDENTITY,
        pairs: &[],
    };
    evaluate(graph, "displacement", &points, &|_| None).unwrap()[0]
}

/// Works something out for every point, with all cores if there are many.
fn each(count: usize, work: impl Fn(usize) -> Vec4 + Sync) -> Vec<Vec4> {
    const FEW: usize = 4096;
    let threads = std::thread::available_parallelism().map_or(1, |threads| threads.get());
    let size = count.div_ceil(threads).max(FEW);
    let mut values = vec![Vec4::ZERO; count];
    std::thread::scope(|scope| {
        for (part, values) in values.chunks_mut(size).enumerate() {
            let work = &work;
            let mut fill = move || {
                for (index, value) in values.iter_mut().enumerate() {
                    *value = work(part * size + index);
                }
            };
            if count > FEW {
                scope.spawn(fill);
            } else {
                fill();
            }
        }
    });
    values
}

impl<'a> Evaluator<'a> {
    fn count(&self) -> usize {
        self.points.places.len()
    }

    fn column(&self, width: u8, work: impl Fn(usize) -> Vec4 + Sync) -> Arc<Column> {
        let values = each(self.count(), work);
        Arc::new(Column { width, values })
    }

    fn same(&self, value: Value) -> Arc<Column> {
        let (width, value) = match value {
            Value::Color(color) => (3, Vec3::from(color).extend(0.0)),
            other => (1, Vec4::splat(other.number())),
        };
        let values = vec![value; self.count()];
        Arc::new(Column { width, values })
    }

    fn input(&mut self, node: &'a Node, input: &Input) -> Option<Arc<Column>> {
        let id = input.id;
        if let Some(wire) = self.graph.wire_to(node.id, id) {
            let source = self.graph.node(wire.from)?;
            let found = self.visit(source)?;
            let part = part_of(source.kind.info(), &wire.output);
            return Some(match part {
                Some(axis) => self.column(1, |i| Vec4::splat(found.values[i][axis])),
                // The color of an image, without how opaque it is.
                None if found.width > 3 && wire.output == "rgb" => {
                    self.column(3, |i| found.values[i].xyz().extend(0.0))
                }
                None => found,
            });
        }
        let points = self.points;
        let is_known = node.kind.info().settings.iter().any(|known| known.id == id);
        if is_known {
            return Some(self.same(node.get(id)));
        }
        Some(match input.free? {
            Free::Uv => self.column(2, |i| points.uvs[i].extend(0.0).extend(0.0)),
            Free::Position => self.column(3, |i| points.places[i].extend(0.0)),
            Free::Time => self.same(Value::Number(0.0)),
            Free::Flat => self.same(Value::Color([0.0, 0.0, 1.0])),
            Free::Facing => self.column(3, |i| points.normals[i].extend(0.0)),
            Free::Up => self.same(Value::Color([0.0, 1.0, 0.0])),
            Free::Nothing => self.same(Value::Number(0.0)),
            Free::Middle => self.same(Value::Color(points.object.w_axis.truncate().to_array())),
        })
    }

    fn visit(&mut self, node: &'a Node) -> Option<Arc<Column>> {
        if let Some(known) = self.known.get(&node.id) {
            return Some(known.clone());
        }
        let made = self.make(node)?;
        self.known.insert(node.id, made.clone());
        Some(made)
    }

    /// How far apart the points are, for something that reads an image at these places.
    fn apart(&self, places: impl Fn(usize) -> Vec3) -> f32 {
        let pairs = self.points.pairs;
        let far = |[a, b]: &[u32; 2]| places(*a as usize).distance(places(*b as usize));
        let mut all: Vec<f32> = pairs
            .iter()
            .map(far)
            .filter(|far| far.is_finite())
            .collect();
        if all.is_empty() {
            return 0.0;
        }
        // Not the average, because of images that start again somewhere.
        let middle = all.len() / 2;
        *all.select_nth_unstable_by(middle, f32::total_cmp).1
    }

    fn make(&mut self, node: &'a Node) -> Option<Arc<Column>> {
        let info = node.kind.info();
        let mut inputs = Vec::new();
        for input in info.inputs {
            inputs.push(self.input(node, input)?);
        }
        let most = inputs.iter().map(|input| input.width).max().unwrap_or(1);
        let at = |input: usize, i: usize| inputs[input].values[i];
        let one = |input: usize, i: usize| inputs[input].values[i].x;
        let three = |input: usize, i: usize| inputs[input].values[i].xyz();
        let number = |id: &str| node.get(id).number();
        let points = self.points;
        // Only the first parts count. The others of a vector are 0, those of a number are all alike.
        let cut = |value: Vec4, width: u8| match width {
            1 => Vec4::splat(value.x),
            2 => value.xy().extend(0.0).extend(0.0),
            3 => value.xyz().extend(0.0),
            _ => value,
        };
        let simple =
            |work: &(dyn Fn(usize) -> Vec4 + Sync)| self.column(most, |i| cut(work(i), most));
        let single =
            |work: &(dyn Fn(usize) -> f32 + Sync)| self.column(1, |i| Vec4::splat(work(i)));
        Some(match node.kind {
            Kind::Material | Kind::Comment => return None,
            Kind::Constant
            | Kind::Constant3Vector
            | Kind::ScalarParameter
            | Kind::VectorParameter => self.same(node.get("value")),
            Kind::Constant2Vector => {
                let value = vec2(number("x"), number("y")).extend(0.0).extend(0.0);
                self.column(2, |_| value)
            }
            Kind::SwitchParameter => {
                let chosen = usize::from(number("value") <= 0.5);
                simple(&|i| at(chosen, i))
            }
            Kind::TextureSample | Kind::TextureParameter => {
                let image = (self.images)(number("image") as u32);
                let reading = reading(node);
                let level = image.as_ref().map_or(0, |image| {
                    image.level(self.apart(|i| at(0, i).xy().extend(0.0)))
                });
                self.column(4, |i| read(image.as_deref(), reading, level, at(0, i).xy()))
            }
            Kind::WorldAlignedTexture => {
                let image = (self.images)(number("image") as u32);
                let (reading, varies) = (reading(node), node.get("vary") == Value::Flag(true));
                let scale = 1.0 / number("size").max(0.001);
                let apart = self.apart(|i| three(0, i) * scale);
                let level = image.as_ref().map_or(0, |image| image.level(apart));
                self.column(4, |i| {
                    let side = |uv: Vec2| {
                        let find = |uv| read(image.as_deref(), reading, level, uv);
                        if varies { varied(&find, uv) } else { find(uv) }
                    };
                    around(three(0, i) * scale, points.normals[i], &side)
                })
            }
            Kind::TextureCoordinate => {
                let tiling = vec2(number("u_tiling"), number("v_tiling"));
                self.column(2, |i| (points.uvs[i] * tiling).extend(0.0).extend(0.0))
            }
            Kind::Panner => {
                let speed = vec2(number("speed_x"), number("speed_y"));
                self.column(2, |i| {
                    (at(0, i).xy() + one(1, i) * speed).extend(0.0).extend(0.0)
                })
            }
            Kind::Rotator => {
                let center = vec2(number("center_x"), number("center_y"));
                self.column(2, |i| {
                    let turn = Vec2::from_angle(one(1, i).to_radians());
                    let turned = center + turn.rotate(at(0, i).xy() - center);
                    turned.extend(0.0).extend(0.0)
                })
            }
            Kind::WorldPosition => self.column(3, |i| points.places[i].extend(0.0)),
            // There is no camera, so every point is seen from straight above it.
            Kind::VertexNormal | Kind::CameraVector => {
                self.column(3, |i| points.normals[i].extend(0.0))
            }
            Kind::Reroute | Kind::NamedReroute => inputs[0].clone(),
            // These are replaced before: see material_functions.rs.
            Kind::MaterialFunction | Kind::FunctionOutput | Kind::NamedRerouteUsage => {
                return None;
            }
            Kind::FunctionInput => {
                let width = node.choice("type") as u8 + 1;
                let values = Vec4::from(["x", "y", "z", "w"].map(number));
                let is_free = self.graph.wire_to(node.id, "preview").is_none();
                self.column(width, |i| match inputs[0].width {
                    _ if is_free => cut(values, width),
                    3 if width == 4 => at(0, i).xyz().extend(1.0),
                    _ => cut(at(0, i), width),
                })
            }
            Kind::Multiply => simple(&|i| at(0, i) * at(1, i)),
            Kind::Add => simple(&|i| at(0, i) + at(1, i)),
            Kind::Subtract => simple(&|i| at(0, i) - at(1, i)),
            Kind::Divide => simple(&|i| at(0, i) / not_zero(at(1, i))),
            Kind::Modulo => simple(&|i| {
                let (a, b) = (at(0, i), not_zero(at(1, i)));
                a - b * (a / b).floor()
            }),
            Kind::Lerp => simple(&|i| at(0, i) + (at(1, i) - at(0, i)) * at(2, i)),
            Kind::OneMinus => simple(&|i| 1.0 - at(0, i)),
            Kind::Power => simple(&|i| {
                let (base, exp) = (at(0, i).max(Vec4::ZERO), at(1, i));
                Vec4::from_array(std::array::from_fn(|part| base[part].powf(exp[part])))
            }),
            Kind::SquareRoot => simple(&|i| at(0, i).max(Vec4::ZERO).map(f32::sqrt)),
            Kind::Min => simple(&|i| at(0, i).min(at(1, i))),
            Kind::Max => simple(&|i| at(0, i).max(at(1, i))),
            Kind::Clamp => simple(&|i| at(0, i).max(at(1, i)).min(at(2, i))),
            Kind::Saturate => simple(&|i| at(0, i).clamp(Vec4::ZERO, Vec4::ONE)),
            Kind::Abs => simple(&|i| at(0, i).abs()),
            Kind::Floor => simple(&|i| at(0, i).floor()),
            Kind::Ceil => simple(&|i| at(0, i).ceil()),
            Kind::Frac => simple(&|i| at(0, i).fract_gl()),
            Kind::Sine | Kind::Cosine => {
                let turns = 2.0 * PI / number("period").max(1e-4);
                let is_sine = node.kind == Kind::Sine;
                let wave = |x: f32| if is_sine { x.sin() } else { x.cos() };
                simple(&|i| (at(0, i) * turns).map(wave))
            }
            Kind::If => {
                let width = inputs[2..].iter().map(|input| input.width).max()?;
                self.column(width, |i| {
                    let more = one(0, i) - one(1, i);
                    let chosen = match () {
                        () if more > 1e-5 => 2,
                        () if more >= -1e-5 => 3,
                        () => 4,
                    };
                    cut(at(chosen, i), width)
                })
            }
            Kind::SmoothStep => single(&|i| smooth_step(one(0, i), one(1, i), one(2, i))),
            Kind::HeightBlend => {
                let soft = (1.0 - number("sharpness").clamp(0.0, 1.0)).max(0.02);
                single(&|i| {
                    let part = one(0, i).clamp(0.0, 1.0);
                    let over = one(2, i) - one(1, i) - 1.0 - soft + part * (2.0 + 2.0 * soft);
                    smooth_step(-soft, soft, over)
                })
            }
            Kind::Desaturation => self.column(3, |i| {
                let color = three(0, i);
                let gray = Vec3::splat(color.dot(vec3(0.2126, 0.7152, 0.0722)));
                (color + (gray - color) * one(1, i)).extend(0.0)
            }),
            Kind::HueShift => self.column(3, |i| {
                let axis = Vec3::splat(1.0 / 3f32.sqrt());
                let turn = Mat3::from_axis_angle(axis, one(1, i) * 2.0 * PI);
                (turn * three(0, i)).max(Vec3::ZERO).extend(0.0)
            }),
            Kind::ComponentMask => {
                let on: Vec<usize> = ["r", "g", "b", "a"]
                    .into_iter()
                    .enumerate()
                    .filter(|(_, id)| node.get(id) == Value::Flag(true))
                    .map(|(index, _)| index)
                    .collect();
                let width = if most == 1 { 1 } else { on.len() as u8 };
                self.column(width, |i| {
                    let value = at(0, i);
                    let mut parts = Vec4::ZERO;
                    for (to, &from) in on.iter().enumerate() {
                        parts[to] = value[from];
                    }
                    cut(parts, width)
                })
            }
            Kind::Append => {
                let first = usize::from(inputs[0].width);
                let width = inputs[0].width + inputs[1].width;
                self.column(width, |i| {
                    let mut value = at(0, i);
                    for part in first..usize::from(width) {
                        value[part] = at(1, i)[part - first];
                    }
                    cut(value, width)
                })
            }
            Kind::Normalize => simple(&|i| at(0, i) / long(at(0, i), most).max(1e-6)),
            Kind::DotProduct => single(&|i| match most {
                1 => one(0, i) * one(1, i),
                _ => cut(at(0, i), most).dot(cut(at(1, i), most)),
            }),
            Kind::CrossProduct => self.column(3, |i| three(0, i).cross(three(1, i)).extend(0.0)),
            Kind::Distance => single(&|i| long(at(0, i) - at(1, i), most)),
            Kind::BlendNormals => self.column(3, |i| {
                let (a, b) = (three(0, i), three(1, i));
                let sum = (a.xy() + b.xy()).extend((a.z * b.z).max(0.001));
                sum.normalize_or(Vec3::Z).extend(0.0)
            }),
            Kind::NormalStrength => self.column(3, |i| {
                let normal = three(0, i);
                let bent = (normal.xy() * one(1, i)).extend(normal.z.max(0.001));
                bent.normalize_or(Vec3::Z).extend(0.0)
            }),
            Kind::Noise => {
                let [scale, least, most] = ["scale", "output_min", "output_max"].map(number);
                let levels = number("levels").round().clamp(1.0, 8.0) as u32;
                let kind = node.choice("function");
                single(&|i| {
                    let place = three(0, i) * scale;
                    let found = match kind {
                        0 => noise(place, levels),
                        kind => gradient_noise(place, levels, kind == 2),
                    };
                    least + (most - least) * found
                })
            }
            Kind::Voronoi => {
                let scale = number("scale");
                self.column(2, |i| cells(three(0, i) * scale).extend(0.0).extend(0.0))
            }
            Kind::Checkerboard => {
                let scale = number("scale");
                single(&|i| {
                    let square = (at(0, i).xy() * scale).floor();
                    (((square.x + square.y) * 0.5).rem_euclid(1.0)) * 2.0
                })
            }
            Kind::SphereMask => {
                let center = Vec3::from(["x", "y", "z"].map(number));
                let size = number("radius").max(1e-5);
                let inside = size * number("hardness").clamp(0.0, 0.999);
                single(&|i| 1.0 - smooth_step(inside, size, three(0, i).distance(center)))
            }
            Kind::Fresnel => {
                // Seen from straight above, only bumps have edges.
                single(&|i| {
                    let edge = 1.0 - three(2, i).dot(points.normals[i]).clamp(0.0, 1.0);
                    // What is left of rounding is no edge.
                    let edge = if edge < 1e-5 { 0.0 } else { edge };
                    let power = edge.powf(one(0, i).max(0.001));
                    power + (1.0 - power) * one(1, i)
                })
            }
            Kind::Slope => {
                single(&|i| points.normals[i].y.abs().clamp(0.0, 1.0).acos() * (2.0 / PI))
            }
            Kind::Time => self.same(Value::Number(0.0)),
            Kind::Constant4Vector => {
                let value = Vec3::from(node.get("value").color()).extend(number("alpha"));
                self.column(4, |_| value)
            }
            // Without a camera, every point is seen from straight above it, and nothing is behind it.
            Kind::ReflectionVector => self.column(3, |i| {
                let (view, normal) = (points.normals[i], three(0, i).normalize_or_zero());
                (-view).reflect(normal).extend(0.0)
            }),
            Kind::VertexTangent => self.column(3, |i| {
                points.normals[i].any_orthonormal_vector().extend(0.0)
            }),
            Kind::TwoSidedSign | Kind::PerInstanceRandom | Kind::SceneDepth => {
                self.same(Value::Number(match node.kind {
                    Kind::TwoSidedSign => 1.0,
                    // Objects that look the same share their shape.
                    Kind::PerInstanceRandom => 0.5,
                    _ => 0.0,
                }))
            }
            Kind::CameraPosition => self.column(3, |i| points.places[i].extend(0.0)),
            Kind::CameraDirection => self.column(3, |i| (-points.normals[i]).extend(0.0)),
            Kind::ObjectPosition => {
                self.same(Value::Color(points.object.w_axis.truncate().to_array()))
            }
            Kind::ObjectScale => {
                let axes = Mat3::from_mat4(points.object);
                let scale = [axes.x_axis, axes.y_axis, axes.z_axis].map(Vec3::length);
                self.same(Value::Color(scale))
            }
            Kind::ObjectOrientation => {
                let up = points.object.y_axis.truncate().normalize_or_zero();
                self.same(Value::Color(up.to_array()))
            }
            Kind::Transform | Kind::TransformPosition => {
                let is_place = node.kind == Kind::TransformPosition;
                let [from, to] = ["from", "to"].map(|id| SPACES[node.choice(id)]);
                let (object, back) = (points.object, points.object.inverse());
                let change = |by: Mat4, value: Vec3| match is_place {
                    true => by.transform_point3(value),
                    false => by.transform_vector3(value),
                };
                self.column(3, |i| {
                    let normal = points.normals[i];
                    let right = normal.any_orthonormal_vector();
                    let around = Mat3::from_cols(right, normal.cross(right), normal);
                    let value = three(0, i);
                    let world = match from {
                        "Object" => change(object, value),
                        "Tangent" => around * value,
                        _ => value,
                    };
                    let found = match to {
                        "Object" => change(back, world),
                        "Tangent" => around.transpose() * world,
                        _ => world,
                    };
                    found.extend(0.0)
                })
            }
            Kind::ScreenPosition => self.column(2, |_| vec2(0.5, 0.5).extend(0.0).extend(0.0)),
            Kind::ViewSize => self.column(2, |_| vec2(1920.0, 1080.0).extend(0.0).extend(0.0)),
            Kind::PixelDepth => self.same(Value::Number(0.0)),
            Kind::SceneColor => self.same(Value::Color([0.0; 3])),
            Kind::DepthFade => single(&|i| one(0, i)),
            // From straight above, height moves nothing.
            Kind::BumpOffset => inputs[0].clone(),
            Kind::Flipbook => {
                let size = vec2(number("columns"), number("rows")).map(f32::round_ties_even);
                let size = size.max(Vec2::ONE);
                self.column(2, |i| {
                    let count = one(1, i).rem_euclid(1.0) * size.x * size.y;
                    let number = (count + 1e-3).floor();
                    let row = (number / size.x).floor();
                    let cell = vec2(number - row * size.x, row);
                    ((at(0, i).xy().fract_gl() + cell) / size)
                        .extend(0.0)
                        .extend(0.0)
                })
            }
            Kind::TextureCrop => {
                let first = vec2(number("left"), number("top"));
                let last = vec2(number("right"), number("bottom"));
                self.column(2, |i| {
                    let uv = first + (last - first) * at(0, i).xy().fract_gl();
                    uv.extend(0.0).extend(0.0)
                })
            }
            Kind::Tangent => {
                let turns = 2.0 * PI / number("period").max(1e-4);
                simple(&|i| (at(0, i) * turns).map(f32::tan))
            }
            Kind::Arcsine => simple(&|i| at(0, i).map(|x| x.clamp(-1.0, 1.0).asin())),
            Kind::Arccosine => simple(&|i| at(0, i).map(|x| x.clamp(-1.0, 1.0).acos())),
            Kind::Arctangent => simple(&|i| at(0, i).map(f32::atan)),
            Kind::Arctangent2 => simple(&|i| {
                let (y, x) = (at(0, i), at(1, i));
                Vec4::from_array(std::array::from_fn(|part| y[part].atan2(x[part])))
            }),
            Kind::Exponential => simple(&|i| at(0, i).map(f32::exp)),
            Kind::Logarithm2 => simple(&|i| at(0, i).map(|x| x.max(1e-6).log2())),
            Kind::Logarithm10 => simple(&|i| at(0, i).map(|x| x.max(1e-6).log10())),
            Kind::Round => simple(&|i| at(0, i).map(f32::round_ties_even)),
            Kind::Truncate => simple(&|i| at(0, i).trunc()),
            Kind::Sign => simple(&|i| {
                at(0, i).map(|x| match x {
                    0.0 => 0.0,
                    _ => x.signum(),
                })
            }),
            Kind::Step => simple(&|i| {
                let (edge, x) = (at(0, i), at(1, i));
                Vec4::from_array(std::array::from_fn(|part| f32::from(x[part] >= edge[part])))
            }),
            // Nothing changes within a point.
            Kind::AntialiasedMask => {
                let threshold = number("threshold");
                single(&|i| ((one(0, i) - threshold) / 1e-6 + 0.5).clamp(0.0, 1.0))
            }
            Kind::Ddx | Kind::Ddy => simple(&|_| Vec4::ZERO),
            Kind::ConstantBiasScale => {
                let (bias, times) = (number("bias"), number("times"));
                simple(&|i| (at(0, i) + bias) * times)
            }
            Kind::Remap => {
                let [low, high, least, most] =
                    ["input_low", "input_high", "target_low", "target_high"].map(number);
                let size = not_zero(Vec4::splat(high - low)).x;
                let clamped = node.get("clamped") == Value::Flag(true);
                simple(&|i| {
                    let part = (at(0, i) - low) / size;
                    let part = match clamped {
                        true => part.clamp(Vec4::ZERO, Vec4::ONE),
                        false => part,
                    };
                    least + (most - least) * part
                })
            }
            Kind::CheapContrast => {
                let more = number("contrast");
                simple(&|i| (at(0, i) * (1.0 + 2.0 * more) - more).clamp(Vec4::ZERO, Vec4::ONE))
            }
            Kind::Blend => {
                let mode = BLENDS[node.choice("mode")];
                self.column(3, |i| {
                    let (base, over) = (three(0, i), three(1, i));
                    let parts = [0, 1, 2].map(|part| blended(mode, base[part], over[part]));
                    (base + (Vec3::from(parts) - base) * one(2, i)).extend(0.0)
                })
            }
            Kind::ThreeColorBlend => self.column(3, |i| {
                let part = one(3, i) * 2.0;
                let first = three(0, i).lerp(three(1, i), part.clamp(0.0, 1.0));
                first
                    .lerp(three(2, i), (part - 1.0).clamp(0.0, 1.0))
                    .extend(0.0)
            }),
            Kind::BlackBody => self.column(3, |i| black_body(one(0, i)).extend(0.0)),
            Kind::FuzzyShading => {
                let [dark, power, bright] =
                    ["core_darkness", "power", "edge_brightness"].map(number);
                self.column(3, |i| {
                    let normal = three(1, i).normalize_or_zero();
                    let middle = normal.dot(points.normals[i]).clamp(0.0, 1.0);
                    let edge = (1.0 - middle).powf(power.max(0.001));
                    (three(0, i) * (1.0 - dark * middle + bright * edge)).extend(0.0)
                })
            }
            Kind::SplitComponents => self.column(4, |i| match most {
                1 => one(0, i) * Vec4::X,
                _ => at(0, i),
            }),
            Kind::Length => single(&|i| long(at(0, i), most)),
            Kind::RotateAboutAxis => self.column(3, |i| {
                let (axis, pivot) = (three(1, i).normalize_or_zero(), three(2, i));
                let (sin, cos) = one(3, i).to_radians().sin_cos();
                let away = three(0, i) - pivot;
                let turned =
                    away * cos + axis.cross(away) * sin + axis * axis.dot(away) * (1.0 - cos);
                (pivot + turned).extend(0.0)
            }),
            Kind::BlendAngleCorrectedNormals => self.column(3, |i| {
                let base = three(0, i);
                let base = base.xy().extend(base.z.max(0.0) + 1.0);
                let detail = three(1, i) * vec3(-1.0, -1.0, 1.0);
                let sum = base * base.dot(detail) / base.z - detail;
                sum.normalize_or(Vec3::Z).extend(0.0)
            }),
            Kind::DeriveNormalZ => self.column(3, |i| {
                let xy = at(0, i).xy();
                let up = (1.0 - xy.length_squared()).max(0.0).sqrt();
                xy.extend(up).extend(0.0)
            }),
            // Bumps don't move anything.
            Kind::NormalFromHeight => self.same(Value::Color([0.0, 0.0, 1.0])),
            Kind::VectorNoise => {
                let scale = number("scale");
                let smooth = node.choice("function") == 0;
                self.column(3, |i| {
                    let place = three(0, i) * scale;
                    let found = match smooth {
                        true => Vec3::from([0.0, 31.7, 74.3].map(|far| noise(place + far, 1))),
                        false => randoms(place.floor().as_ivec3()),
                    };
                    found.extend(0.0)
                })
            }
            Kind::Gradient => {
                let shape = node.choice("shape");
                single(&|i| {
                    let uv = at(0, i).xy();
                    let away = uv - 0.5;
                    let found = match shape {
                        0 => 1.0 - 2.0 * away.length(),
                        1 => 1.0 - 2.0 * (away.x.abs() + away.y.abs()),
                        2 => uv.x,
                        3 => uv.y,
                        _ => away.y.atan2(away.x) / (2.0 * PI) + 0.5,
                    };
                    found.clamp(0.0, 1.0)
                })
            }
            Kind::WorldAlignedBlend => {
                let (sharp, bias) = (number("contrast"), number("bias"));
                single(&|i| {
                    let up = three(0, i).normalize_or_zero().y + bias;
                    (up * sharp * 0.5 + 0.5).clamp(0.0, 1.0)
                })
            }
        })
    }
}

/// Which single part an output gives. None if it gives all of them.
fn part_of(info: &Info, output: &str) -> Option<usize> {
    match output {
        "r" | "x" => Some(0),
        "g" | "y" | "cell" => Some(1),
        "b" | "z" => Some(2),
        "a" => Some(3),
        "out" if info.kind == Kind::Voronoi => Some(0),
        _ => None,
    }
}

/// `graph_blend` in graph.wgsl, for one part of a color.
fn blended(mode: &str, a: f32, b: f32) -> f32 {
    let screen = 1.0 - (1.0 - a) * (1.0 - b);
    match mode {
        "Color Burn" => (1.0 - (1.0 - a) / b.max(1e-4)).clamp(0.0, 1.0),
        "Color Dodge" => (a / (1.0 - b).max(1e-4)).clamp(0.0, 1.0),
        "Darken" => a.min(b),
        "Difference" => (a - b).abs(),
        "Exclusion" => a + b - 2.0 * a * b,
        "Hard Light" if b < 0.5 => 2.0 * a * b,
        "Overlay" if a < 0.5 => 2.0 * a * b,
        "Hard Light" | "Overlay" => 2.0 * screen - 1.0,
        "Lighten" => a.max(b),
        "Linear Burn" => (a + b - 1.0).max(0.0),
        "Linear Dodge" => a + b,
        "Linear Light" => (a + 2.0 * b - 1.0).max(0.0),
        "Pin Light" if b < 0.5 => a.min(2.0 * b),
        "Pin Light" => a.max(2.0 * b - 1.0),
        "Screen" => screen,
        _ if b < 0.5 => 2.0 * a * b + a * a * (1.0 - 2.0 * b),
        _ => a.max(0.0).sqrt() * (2.0 * b - 1.0) + 2.0 * a * (1.0 - b),
    }
}

/// `graph_black_body` in graph.wgsl.
fn black_body(temperature: f32) -> Vec3 {
    let t = temperature.clamp(0.0, 15000.0);
    let u = (0.860_117_76 + 1.541_182_5e-4 * t + 1.286_412e-7 * t * t)
        / (1.0 + 8.424_202_4e-4 * t + 7.081_451_6e-7 * t * t);
    let v = (0.317_398_73 + 4.228_062_5e-5 * t + 4.204_817e-8 * t * t)
        / (1.0 - 2.897_418_2e-5 * t + 1.614_560_5e-7 * t * t);
    let all = 2.0 * u - 8.0 * v + 4.0;
    let (x, y) = (3.0 * u / all, 2.0 * v / all);
    let c = vec3(x / y, 1.0, (1.0 - x - y) / y);
    let color = vec3(
        c.dot(vec3(3.240_454_2, -1.537_138_5, -0.498_531_4)),
        c.dot(vec3(-0.969_266, 1.876_010_8, 0.041_556)),
        c.dot(vec3(0.055_643_4, -0.204_025_9, 1.057_225_2)),
    );
    color.max(Vec3::ZERO) * (0.0004 * t).powi(4)
}

fn long(value: Vec4, width: u8) -> f32 {
    match width {
        1 => value.x.abs(),
        2 => value.xy().length(),
        3 => value.xyz().length(),
        _ => value.length(),
    }
}

fn not_zero(value: Vec4) -> Vec4 {
    value.map(|part| if part == 0.0 { 1e-6 } else { part })
}

fn smooth_step(low: f32, high: f32, value: f32) -> f32 {
    let part = ((value - low) / (high - low).max(1e-5)).clamp(0.0, 1.0);
    part * part * (3.0 - 2.0 * part)
}

fn reading(node: &Node) -> &'static str {
    let known = node.get("read_as");
    let mut readings = READINGS.into_iter();
    readings
        .find(|reading| *reading == known.text())
        .unwrap_or(READINGS[0])
}

fn read(image: Option<&Heights>, reading: &str, level: usize, uv: Vec2) -> Vec4 {
    let Some(image) = image else {
        return match reading {
            "Normal" => Vec4::new(0.0, 0.0, 1.0, 1.0),
            _ => Vec4::ONE,
        };
    };
    let found = image.read(level, uv);
    match reading {
        "Color" => found.xyz().map(from_srgb).extend(found.w),
        "Normal" => (found.xyz() * 2.0 - 1.0).extend(found.w),
        _ => found,
    }
}

fn from_srgb(value: f32) -> f32 {
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

/// `graph_side` in graph.wgsl.
fn varied(find: &impl Fn(Vec2) -> Vec4, uv: Vec2) -> Vec4 {
    let place = uv * 1.7;
    let leaning = vec2(place.x - place.y * 0.577_350_3, place.y * 1.154_700_5);
    let start = leaning.floor();
    let inside = leaning - start;
    let last = 1.0 - inside.x - inside.y;
    let (near, first) = match last <= 0.0 {
        true => (vec3(-last, 1.0 - inside.y, 1.0 - inside.x), ivec3(1, 1, 0)),
        false => (inside.extend(last).zxy(), IVec3::ZERO),
    };
    let mut weights = near.powf(7.0);
    weights /= weights.element_sum();
    weights = (weights - 0.04).max(Vec3::ZERO);
    weights /= weights.element_sum();
    let start = start.as_ivec2().extend(0);
    let corners = [first, ivec3(1, 0, 0), ivec3(0, 1, 0)].map(|step| start + step);
    let parts = weights.to_array().into_iter().zip(corners);
    (parts.filter(|(weight, _)| *weight > 0.0))
        .map(|(weight, place)| {
            let moved = vec2(corner(place), corner(place + ivec3(0, 0, 7)));
            weight * find(uv + moved)
        })
        .sum()
}

/// `graph_world_image` in graph.wgsl. Bumps are left as the image has them. An image that grows with the
/// distance keeps its size here, since the shape of a mesh doesn't depend on where the camera is.
fn around(at: Vec3, normal: Vec3, side: &impl Fn(Vec2) -> Vec4) -> Vec4 {
    let mut weights = normal.abs().powf(6.0);
    weights /= weights.element_sum();
    weights = (weights - 0.03).max(Vec3::ZERO);
    weights /= weights.element_sum();
    let way = normal.map(|part| if part >= 0.0 { 1.0 } else { -1.0 });
    let mut sum = Vec4::ZERO;
    if weights.y > 0.0 {
        sum += weights.y * side(at.xz());
    }
    if weights.x > 0.0 {
        sum += weights.x * side(vec2(-at.z * way.x, -at.y));
    }
    if weights.z > 0.0 {
        sum += weights.z * side(vec2(at.x * way.z, -at.y));
    }
    sum
}

fn pcg(value: u32) -> u32 {
    let state = value.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    let word = ((state >> ((state >> 28) + 4)) ^ state).wrapping_mul(277_803_737);
    (word >> 22) ^ word
}

fn corner(place: IVec3) -> f32 {
    let [x, y, z] = place.to_array().map(|part| part as u32);
    let inner = pcg(y.wrapping_add(pcg(z)));
    (pcg(x.wrapping_add(inner)) >> 8) as f32 / 16_777_216.0
}

fn noise(mut place: Vec3, levels: u32) -> f32 {
    let (mut sum, mut size, mut total) = (0.0, 0.5, 0.0);
    let mix = |a: f32, b: f32, part: f32| a + (b - a) * part;
    for _ in 0..levels {
        let first = place.floor().as_ivec3();
        let f = place - place.floor();
        let s = f * f * (3.0 - 2.0 * f);
        let ends = [0, 1].map(|z| {
            let row = |y| {
                let [a, b] = [0, 1].map(|x| corner(first + ivec3(x, y, z)));
                mix(a, b, s.x)
            };
            mix(row(0), row(1), s.y)
        });
        sum += size * mix(ends[0], ends[1], s.z);
        total += size;
        size *= 0.5;
        place = place * 2.0 + 17.0;
    }
    ((sum / total - 0.5) * 1.8 + 0.5).clamp(0.0, 1.0)
}

fn randoms(cell: IVec3) -> Vec3 {
    let steps = [ivec3(0, 0, 0), ivec3(131, 0, 0), ivec3(0, 131, 0)];
    Vec3::from(steps.map(|step| corner(cell + step)))
}

fn gradient_noise(mut place: Vec3, levels: u32, folds: bool) -> f32 {
    let (mut sum, mut size, mut total) = (0.0, 0.5, 0.0);
    for _ in 0..levels {
        let f = place - place.floor();
        let s = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
        let mut found = 0.0;
        for j in 0..8 {
            let step = ivec3(j & 1, (j >> 1) & 1, j >> 2);
            let slope = randoms(place.floor().as_ivec3() + step) * 2.0 - 1.0;
            let step = step.as_vec3();
            let weight = (1.0 - s) + (2.0 * s - 1.0) * step;
            found += weight.element_product() * slope.dot(f - step);
        }
        sum += size
            * if folds {
                found.abs() * 2.0 - 0.5
            } else {
                found
            };
        total += size;
        size *= 0.5;
        place = place * 2.0 + 17.0;
    }
    (sum / total + 0.5).clamp(0.0, 1.0)
}

fn cells(place: Vec3) -> Vec2 {
    let first = place.floor().as_ivec3();
    let inside = place - place.floor();
    let (mut nearest, mut found) = (1e9, 0.0);
    for i in 0..27 {
        let step = ivec3(i % 3, i / 3 % 3, i / 9) - 1;
        let cell = first + step;
        let point = vec3(
            corner(cell),
            corner(cell + ivec3(131, 0, 0)),
            corner(cell + ivec3(0, 131, 0)),
        );
        let far = (step.as_vec3() + point - inside).length_squared();
        if far < nearest {
            nearest = far;
            found = corner(cell + ivec3(0, 0, 131));
        }
    }
    vec2(nearest.sqrt(), found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::material_graph::{KINDS, tests::everything};

    fn at(graph: &Graph, uv: Vec2, place: Vec3) -> Option<f32> {
        // The left half is black, and the right half white.
        let pixels = (0..16).map(|i| [if i % 4 < 2 { 0 } else { u16::MAX }; 4]);
        let image = Arc::new(Heights::new(pixels.collect()));
        let points = Points {
            uvs: &[uv],
            places: &[place],
            normals: &[Vec3::Y],
            object: Mat4::from_translation(Vec3::X),
            pairs: &[],
        };
        let found = evaluate(graph, "displacement", &points, &|_| Some(image.clone()))?;
        Some(found[0])
    }

    /// What one node gives there.
    fn one(kind: Kind, settings: &[(&str, f32)], output: &str) -> f32 {
        let mut graph = Graph::default();
        let node = graph.add(kind, [0.0; 2]).unwrap();
        for (id, value) in settings {
            graph.set(node, id, Value::Number(*value)).unwrap();
        }
        graph.connect(node, output, 1, "displacement").unwrap();
        at(&graph, vec2(0.75, 0.25), vec3(0.4, 2.0, 0.7)).unwrap()
    }

    #[test]
    fn nodes_give_what_they_say() {
        for (kind, settings, output, wanted) in [
            (Kind::Constant, &[("value", 0.3)][..], "out", 0.3),
            (Kind::Subtract, &[("a", 1.0), ("b", 0.25)], "out", 0.75),
            (Kind::Divide, &[("a", 1.0), ("b", 4.0)], "out", 0.25),
            (Kind::Modulo, &[("a", 5.5), ("b", 2.0)], "out", 1.5),
            (Kind::Min, &[("a", 5.5), ("b", 2.0)], "out", 2.0),
            (Kind::Max, &[("a", 5.5), ("b", 2.0)], "out", 5.5),
            (Kind::Distance, &[("a", 5.5), ("b", 2.0)], "out", 3.5),
            (Kind::If, &[("a", 1.0), ("greater", 7.0)], "out", 7.0),
            (Kind::If, &[("a", 0.5), ("equal", 6.0)], "out", 6.0),
            (Kind::If, &[("a", 0.0), ("less", 5.0)], "out", 5.0),
            (Kind::SwitchParameter, &[("on", 3.0)], "out", 3.0),
            (Kind::WorldPosition, &[], "y", 2.0),
            (Kind::Checkerboard, &[("scale", 2.0)], "out", 1.0),
            (Kind::Slope, &[], "out", 0.0),
            (Kind::TextureSample, &[("image", 1.0)], "r", 1.0),
            (Kind::SphereMask, &[("y", 2.0), ("radius", 2.0)], "out", 1.0),
        ] {
            let found = one(kind, settings, output);
            assert!((found - wanted).abs() < 1e-4, "{kind:?} gives {found}");
        }
        let random = one(Kind::Voronoi, &[], "cell");
        assert!((0.0..1.0).contains(&random) && one(Kind::Voronoi, &[], "out") < 1.74);
    }

    #[test]
    fn the_color_of_an_image_has_three_parts() {
        // Its last part is 1, which must not count.
        let mut graph = Graph::default();
        let image = graph.add(Kind::TextureSample, [0.0; 2]).unwrap();
        graph.set(image, "image", Value::Number(1.0)).unwrap();
        let black = vec2(0.25, 0.25);
        let far = graph.add(Kind::Distance, [0.0; 2]).unwrap();
        graph.connect(image, "rgb", far, "a").unwrap();
        graph.connect(far, "out", 1, "displacement").unwrap();
        assert_eq!(at(&graph, black, Vec3::ZERO), Some(0.0));
        let both = graph.add(Kind::Append, [0.0; 2]).unwrap();
        let mask = graph.add(Kind::ComponentMask, [0.0; 2]).unwrap();
        graph.set(mask, "r", Value::Flag(false)).unwrap();
        graph.set(mask, "g", Value::Flag(false)).unwrap();
        graph.set(mask, "a", Value::Flag(true)).unwrap();
        graph.connect(image, "rgb", both, "a").unwrap();
        graph.connect(image, "r", both, "b").unwrap();
        graph.connect(both, "out", mask, "input").unwrap();
        graph.connect(mask, "out", 1, "displacement").unwrap();
        assert_eq!(at(&graph, black, Vec3::ZERO), Some(0.0));
    }

    #[test]
    fn every_kind_of_node_gives_a_number() {
        let graph = everything(1);
        for info in KINDS.iter().filter(|info| !info.outputs.is_empty()) {
            let mut graph = graph.clone();
            let mut nodes = graph.nodes.iter();
            // Functions are tried in material_functions.rs.
            let Some(node) = nodes.find(|node| node.kind == info.kind) else {
                continue;
            };
            let node = node.id;
            // Whatever it gives, its first part is a number.
            let (length, mask) = (
                graph.add(Kind::Normalize, [0.0; 2]).unwrap(),
                graph.add(Kind::ComponentMask, [0.0; 2]).unwrap(),
            );
            graph.set(mask, "g", Value::Flag(false)).unwrap();
            graph
                .connect(node, info.outputs[0].id, length, "input")
                .unwrap();
            graph.connect(length, "out", mask, "input").unwrap();
            graph.connect(mask, "out", 1, "displacement").unwrap();
            let found = at(&graph, vec2(0.6, 0.3), vec3(0.4, 2.0, 0.7));
            assert!(found.is_some_and(f32::is_finite), "{:?}", info.kind);
        }
    }

    /// Both have the same formulas, so a mistake in one of them gives the wrong heights.
    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn the_graphics_card_gives_the_same() {
        use crate::{gfx, materials::Graphs, renderer::FrameUniform};
        use wgpu::BufferUsages;
        let (uv, place) = (vec2(0.6, 0.3), vec3(0.4, 2.0, 0.7));
        let normal = vec3(0.3, 0.8, 0.5).normalize();
        let object = Mat4::from_scale_rotation_translation(
            vec3(1.0, 2.0, 0.5),
            glam::Quat::from_rotation_z(0.7),
            vec3(3.0, 1.0, -2.0),
        );
        let points = Points {
            uvs: &[uv],
            places: &[place],
            normals: &[normal],
            object,
            pairs: &[],
        };
        let (mut all_expected, mut made) = (Vec::new(), Vec::new());
        // What depends on the camera or on images isn't the same on purpose.
        let known = KINDS.iter().filter(|info| {
            !info.outputs.is_empty()
                && !info.kind.has_image()
                && !matches!(
                    info.kind,
                    Kind::MaterialFunction
                        | Kind::NamedRerouteUsage
                        | Kind::CameraPosition
                        | Kind::CameraDirection
                        | Kind::ScreenPosition
                        | Kind::ViewSize
                        | Kind::PixelDepth
                        | Kind::SceneDepth
                        | Kind::SceneColor
                        | Kind::VertexTangent
                )
        });
        for info in known {
            let mut versions = vec![None];
            for setting in info.settings {
                let choices = info.kind.choices(setting.id).unwrap_or_default();
                let seen = choices
                    .iter()
                    .filter(|choice| !["Camera", "Tangent"].contains(choice));
                versions.extend(seen.map(|choice| Some((setting.id, *choice))));
            }
            for version in versions {
                for connects in [false, true] {
                    let mut graph = Graph::default();
                    let mut add = |kind, value| {
                        let node = graph.add(kind, [0.0; 2]).unwrap();
                        for (id, value) in value {
                            graph.set(node, id, value).unwrap();
                        }
                        node
                    };
                    let color = Value::Color([0.2, 0.7, 0.5]);
                    let sources = [
                        add(Kind::Constant3Vector, vec![("value", color)]),
                        add(
                            Kind::Constant2Vector,
                            vec![("x", Value::Number(0.3)), ("y", Value::Number(-0.7))],
                        ),
                        add(Kind::Constant, vec![("value", Value::Number(0.35))]),
                    ];
                    let node = add(info.kind, Vec::new());
                    if info.kind == Kind::Transform {
                        graph
                            .set(node, "from", Value::Text("World".into()))
                            .unwrap();
                    }
                    if let Some((id, choice)) = version {
                        graph.set(node, id, Value::Text(choice.into())).unwrap();
                    }
                    for (index, input) in info.inputs.iter().enumerate() {
                        // Some with the first ones only, to have different values in them.
                        let is_needed = input.free.is_none()
                            && !info.settings.iter().any(|setting| setting.id == input.id);
                        if is_needed || connects && index != 1 {
                            let fits =
                                |&from: &u32| graph.connect(from, "out", node, input.id).is_ok();
                            assert!(sources.iter().any(fits));
                        }
                    }
                    let compiled = graph.compile(Some(node));
                    let problems = &compiled.problems;
                    assert!(!compiled.code.is_empty(), "{:?}: {problems:?}", info.kind);
                    let values = compiled.slots.iter().map(|slot| {
                        let value = graph.node(slot.node).unwrap().get(slot.setting);
                        Vec3::from(value.color()).extend(0.0).to_array()
                    });
                    let values: Vec<_> = [[0.0; 4]].into_iter().chain(values).collect();
                    made.push((compiled, values));
                    let mut evaluator = Evaluator {
                        graph: &graph,
                        points: &points,
                        images: &|_| None,
                        known: HashMap::new(),
                    };
                    let found = evaluator.visit(graph.node(node).unwrap()).unwrap();
                    let value = match part_of(info, info.outputs[0].id) {
                        Some(part) => Vec3::splat(found.values[0][part]),
                        None if found.width == 1 => Vec3::splat(found.values[0].x),
                        None => found.values[0].xyz(),
                    };
                    all_expected.push((info.kind, version, connects, value));
                }
            }
        }
        let gpu = pollster::block_on(crate::gpu::Gpu::new(
            crate::gpu::Gpu::instance(),
            None,
            false,
        ));
        let device = &gpu.device;
        let rows = [0, 1, 2].map(|row| format!("vec4f{:?}", object.row(row).to_array()));
        let [x, y, z] = rows.map(|row| row.replace('[', "(").replace(']', ")"));
        let source = format!(
            "@group(0) @binding(1) var<storage, read> parameters: array<vec4f>;
            @group(0) @binding(2) var colors: texture_2d_array<f32>;
            @group(0) @binding(3) var values: texture_2d_array<f32>;
            @group(0) @binding(4) var image_sampler: sampler;
            @group(0) @binding(5) var<storage, read> starts: array<u32>;
            @group(0) @binding(6) var<storage, read_write> found: array<vec4f>;
            @compute @workgroup_size(1)
            fn main(@builtin(global_invocation_id) id: vec3u) {{
                var p: GraphPlace;
                p.uv = vec2f({}, {});
                p.position = vec3f({}, {}, {});
                p.normal = vec3f({}, {}, {});
                p.view = p.normal;
                p.model = array({x}, {y}, {z});
                p.random = 0.5;
                p.front = 1.0;
                p.behind = FAR_BEHIND;
                // Everything that is bound has to be used.
                if id.y > 0u {{
                    found[0] = frame.size * graph_image(id.z, 1u, p.uv, p.uv, p.uv);
                }}
                found[id.x] = vec4f(run_graph(id.x + 1u, starts[id.x], p).color, 1.0);
            }}",
            uv.x, uv.y, place.x, place.y, place.z, normal.x, normal.y, normal.z
        );
        let mut wrong = Vec::new();
        // Lavapipe finds no more than about 80 of them in one shader.
        const MOST: usize = 60;
        for (made, expected) in made.chunks(MOST).zip(all_expected.chunks(MOST)) {
            let mut graphs = Graphs::default();
            let mut starts = Vec::new();
            for (compiled, values) in made {
                graphs.add_code(compiled).unwrap();
                starts.push(graphs.parameters.len() as u32);
                graphs.parameters.extend(values);
            }
            let module = gfx::shader_with(device, "nodes", &graphs.shader_code(), &source);
            let pipeline = gfx::compute_pipeline(device, "nodes", &module, "main");
            let frame = FrameUniform::plain(Mat4::IDENTITY, Vec3::Z, 1.0);
            let usage = BufferUsages::STORAGE;
            let uniform = gfx::buffer(device, "frame", &[frame], BufferUsages::UNIFORM);
            let parameters = gfx::buffer(device, "parameters", &graphs.parameters, usage);
            let starts = gfx::buffer(device, "starts", &starts, usage);
            let empty = vec![Vec4::ZERO; expected.len()];
            let found = gfx::buffer(device, "found", &empty, usage | BufferUsages::COPY_SRC);
            let image = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("nothing"),
                size: Default::default(),
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            let image = image.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                ..Default::default()
            });
            let sampler = device.create_sampler(&Default::default());
            let bindings = gfx::bind(
                device,
                &pipeline.get_bind_group_layout(0),
                &[
                    (0, uniform.as_entire_binding()),
                    (1, parameters.as_entire_binding()),
                    (2, wgpu::BindingResource::TextureView(&image)),
                    (3, wgpu::BindingResource::TextureView(&image)),
                    (4, wgpu::BindingResource::Sampler(&sampler)),
                    (5, starts.as_entire_binding()),
                    (6, found.as_entire_binding()),
                ],
            );
            let mut encoder = device.create_command_encoder(&Default::default());
            let size = (expected.len() as u32 * 8, 1);
            gfx::compute(&mut encoder, &mut None, "nodes", &pipeline, &bindings, size);
            let bytes = found.size();
            let copy = device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: bytes,
                usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            encoder.copy_buffer_to_buffer(&found, 0, &copy, 0, bytes);
            gpu.queue.submit([encoder.finish()]);
            let found: Vec<Vec4> = bytemuck::pod_collect_to_vec(&gpu.read_buffer(&copy).unwrap());
            for ((kind, version, connects, expected), found) in expected.iter().zip(found) {
                let found = found.xyz();
                let most = expected.abs().max_element().max(1.0);
                // Not if one of them isn't a number, either.
                let apart = (found - *expected).abs().max_element();
                if apart.is_nan() || apart > 2e-3 * most {
                    wrong.push(format!(
                        "{kind:?} {version:?} {connects}: {found} not {expected}"
                    ));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
}
