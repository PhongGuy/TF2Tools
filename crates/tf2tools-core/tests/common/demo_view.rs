//! A synthetic Source BSP v20 and HL2DEMO header, written byte by byte so the demo viewer's tests
//! carry no third-party content. Shared by core's tests and, through `#[path]`, the app's.

/// What the synthetic map holds besides its fixed faces: a world floor (DEV/GREY, z 0), a
/// TOOLS/TOOLSCLIP face (z 8), a NODRAW face (z 16) and brush model `*1`, a 64x64 floor. Every
/// texture is 64x64 with texture axes along x and y, so a floor corner's UV is its position / 64.
#[derive(Clone, Debug)]
pub struct BspOptions {
    /// The `"origin"` and `"angles"` of the entity whose model is `*1`.
    pub brush: (&'static str, &'static str),
    /// The `"classname"` of the entity whose model is `*1`.
    pub brush_class: &'static str,
    /// That entity's `"rendermode"`, written only when set.
    pub brush_rendermode: Option<&'static str>,
    /// Each `info_player_teamspawn`'s `"origin"` and `"angles"`, in entity-lump order.
    pub spawns: Vec<(&'static str, &'static str)>,
    /// Gives the first face a plane index past the plane lump, which vbsp's `Face::normal` unwraps.
    pub bad_plane: bool,
    /// Every face uses the TOOLS texture, so nothing is drawn.
    pub only_tools: bool,
    /// The name of texture 0, the world floor's.
    pub grey_name: &'static str,
    /// Brush model `*1` uses texture 3, DEV/BLUE, instead of texture 0.
    pub brush_blue: bool,
    /// The world floor is lit: style 0 only, light offset 0, lightmap mins `[0, 0]`, size `[4, 4]`.
    pub lit: bool,
    /// Brush model `*1`'s face is lit as `lit` lights the world floor, in both face lumps.
    pub lit_brush: bool,
    /// Bytes placed as the lighting lump (8).
    pub lighting: Option<Vec<u8>>,
    /// Brush model `*1`'s face keeps only its first two edges, too few for a triangle.
    pub short_brush: bool,
    /// An HDR-only compile: the world floor is lit as `lit` describes only in the HDR faces
    /// lump (58); its LDR record has light offset -1 and styles 255, and lump 8 is empty.
    pub hdr_only: bool,
    /// With `hdr_only`, the HDR faces lump is cut to 30 bytes, short of the first record.
    pub short_faces_hdr: bool,
    /// Bytes placed as the pakfile lump (40) instead of an empty zip.
    pub pakfile: Option<Vec<u8>>,
    /// Bytes placed as the HDR lighting lump (53); the HDR faces lump (58) is written too.
    pub hdr_lighting: Option<Vec<u8>>,
    /// The leaf lump's (10) version: 0 writes 56-byte leaves, 1 writes 32-byte leaves.
    pub leaf_version: i32,
    /// Splits the world at x = `split_dist` into two leaves; see [`Split`].
    pub split: Option<Split>,
    /// The x of the split plane.
    pub split_dist: f32,
    /// Worldspawn's `"skyname"`, written only when set.
    pub sky_name: Option<&'static str>,
    /// Extra entity bodies (`"key" "value"` lines), each wrapped in braces.
    pub entities: Vec<String>,
    /// The `sprp` v10 records; the dictionary is the distinct models in first-use order.
    pub props: Vec<PropSpec>,
    /// The `sprp` leaf list.
    pub prop_leaves: Vec<u16>,
}

/// The root node splits on plane 1 (x = `split_dist`): leaf 0 in front is empty, cluster 1,
/// area 1; leaf 1 behind is cluster 0, area 2, and solid when `back_solid`.
#[derive(Clone, Debug)]
pub struct Split {
    pub back_solid: bool,
}

/// One static prop record as the `sprp` lump stores it.
#[derive(Clone, Debug)]
pub struct PropSpec {
    pub model: &'static str,
    pub origin: [f32; 3],
    pub angles: [f32; 3],
    pub skin: i32,
    pub first_leaf: u16,
    pub leaf_count: u16,
    pub flags: u32,
}

impl PropSpec {
    /// `model` standing at `origin`, every other field zero.
    pub fn at(model: &'static str, origin: [f32; 3]) -> PropSpec {
        PropSpec {
            model,
            origin,
            angles: [0.0; 3],
            skin: 0,
            first_leaf: 0,
            leaf_count: 0,
            flags: 0,
        }
    }
}

impl Default for BspOptions {
    fn default() -> Self {
        Self {
            brush: ("100 0 0", "0 90 0"),
            brush_class: "func_brush",
            brush_rendermode: None,
            spawns: vec![("10 20 30", "0 45 0"), ("500 500 500", "0 180 0")],
            bad_plane: false,
            only_tools: false,
            grey_name: "DEV/GREY",
            brush_blue: false,
            lit: false,
            lit_brush: false,
            lighting: None,
            short_brush: false,
            hdr_only: false,
            short_faces_hdr: false,
            pakfile: None,
            hdr_lighting: None,
            leaf_version: 0,
            split: None,
            split_dist: 32.0,
            sky_name: None,
            entities: Vec::new(),
            props: Vec::new(),
            prop_leaves: Vec::new(),
        }
    }
}

fn f32s(out: &mut Vec<u8>, values: &[f32]) {
    for v in values {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

fn i32s(out: &mut Vec<u8>, values: &[i32]) {
    for v in values {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

fn u16s(out: &mut Vec<u8>, values: &[u16]) {
    for v in values {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

fn i16s(out: &mut Vec<u8>, values: &[i16]) {
    for v in values {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

/// The map as `Bsp::read` accepts it: every lump vbsp 0.9.2 insists on (a node, its leaf, a
/// game lump with an empty `sprp`, an empty-zip pakfile) and the faces and entities above.
pub fn bsp(opts: &BspOptions) -> Vec<u8> {
    // Texture names 0 GREY, 1 TOOLS, 2 NODRAW-flagged, 3 BLUE; texinfo i uses texdata i.
    let names = [
        opts.grey_name,
        "TOOLS/TOOLSCLIP",
        "DEV/NODRAWISH",
        "DEV/BLUE",
    ];
    let (mut strdata, mut table) = (Vec::new(), Vec::new());
    for name in names {
        i32s(&mut table, &[strdata.len() as i32]);
        strdata.extend_from_slice(name.as_bytes());
        strdata.push(0);
    }
    let (mut texdata, mut texinfo) = (Vec::new(), Vec::new());
    for (i, flags) in [(0, 0), (1, 0), (2, 0x80), (3, 0)] {
        let reflectivity = if i == 3 { [0.1, 0.2, 0.9] } else { [0.5; 3] };
        f32s(&mut texdata, &reflectivity);
        i32s(&mut texdata, &[i, 64, 64, 64, 64]);
        // Texture u, v then lightmap u, v: one texel per unit, one luxel per 16 units.
        f32s(&mut texinfo, &[1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
        f32s(
            &mut texinfo,
            &[1.0 / 16.0, 0.0, 0.0, 0.0, 0.0, 1.0 / 16.0, 0.0, 0.0],
        );
        i32s(&mut texinfo, &[flags, i]);
    }
    // Four 64x64 quads: world GREY z 0, TOOLS z 8, NODRAW z 16, then model 1's GREY z 0.
    let (mut verts, mut edges, mut surf, mut faces, mut faces_hdr) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    edges.extend_from_slice(&[0u8; 4]);
    let mut vert_count = 0u16;
    let mut edge_count = 1i32;
    let quads = [(0.0, 0i16), (8.0, 1), (16.0, 2), (0.0, 0)];
    for (n, (z, texture)) in quads.into_iter().enumerate() {
        let texture = if opts.only_tools {
            1
        } else if opts.brush_blue && n == 3 {
            3
        } else {
            texture
        };
        for (x, y) in [(0.0, 0.0), (64.0, 0.0), (64.0, 64.0), (0.0, 64.0)] {
            f32s(&mut verts, &[x, y, z]);
        }
        let first = (surf.len() / 4) as i32;
        for i in 0..4u16 {
            edges.extend_from_slice(&(vert_count + i).to_le_bytes());
            edges.extend_from_slice(&(vert_count + (i + 1) % 4).to_le_bytes());
            i32s(&mut surf, &[edge_count]);
            edge_count += 1;
        }
        vert_count += 4;
        let plane: u16 = if opts.bad_plane && n == 0 { 7 } else { 0 };
        let used = if opts.short_brush && n == 3 { 2 } else { 4 };
        // The LDR and HDR records share geometry and differ only in the floor's lighting.
        let record = |out: &mut Vec<u8>, lit: bool, hdr_unlit: bool| {
            out.extend_from_slice(&plane.to_le_bytes());
            out.extend_from_slice(&[0, 0]);
            i32s(out, &[first]);
            i16s(out, &[used, texture, -1, -1]);
            // Styles, light offset, area, lightmap mins and size, original face.
            if lit {
                out.extend_from_slice(&[0, 255, 255, 255]);
                i32s(out, &[0]);
                f32s(out, &[0.0]);
                i32s(out, &[0, 0, 4, 4, -1]);
            } else if hdr_unlit {
                out.extend_from_slice(&[255; 4]);
                i32s(out, &[-1]);
                f32s(out, &[0.0]);
                i32s(out, &[0, 0, 4, 4, -1]);
            } else {
                out.extend_from_slice(&[0; 4]);
                i32s(out, &[-1]);
                f32s(out, &[0.0]);
                i32s(out, &[0, 0, 0, 0, -1]);
            }
            out.extend_from_slice(&[0; 8]);
        };
        let floor = n == 0 && (opts.lit || opts.hdr_only);
        let brush_lit = n == 3 && opts.lit_brush;
        let lit = floor || brush_lit;
        record(&mut faces, lit && !opts.hdr_only, lit && opts.hdr_only);
        record(&mut faces_hdr, lit, false);
    }
    if opts.short_faces_hdr {
        faces_hdr.truncate(30);
    }
    let mut planes = Vec::new();
    f32s(&mut planes, &[0.0, 0.0, 1.0, 0.0]);
    i32s(&mut planes, &[2]);
    if opts.split.is_some() {
        f32s(&mut planes, &[1.0, 0.0, 0.0, opts.split_dist]);
        i32s(&mut planes, &[0]);
    }
    let mut models = Vec::new();
    f32s(
        &mut models,
        &[0.0, 0.0, 0.0, 64.0, 64.0, 16.0, 0.0, 0.0, 0.0],
    );
    i32s(&mut models, &[0, 0, 3]);
    f32s(
        &mut models,
        &[0.0, 0.0, 0.0, 64.0, 64.0, 0.0, 0.0, 0.0, 0.0],
    );
    i32s(&mut models, &[0, 3, 1]);
    let mut nodes = Vec::new();
    let node = if opts.split.is_some() {
        [1, -1, -2]
    } else {
        [0, -1, -1]
    };
    i32s(&mut nodes, &node);
    i16s(&mut nodes, &[0, 0, 0, 64, 64, 16]);
    nodes.extend_from_slice(&0u16.to_le_bytes());
    nodes.extend_from_slice(&3u16.to_le_bytes());
    i16s(&mut nodes, &[0, 0]);
    let sky_name = opts
        .sky_name
        .map_or(String::new(), |v| format!("\"skyname\" \"{v}\"\n"));
    let mut ents = format!("{{\n\"classname\" \"worldspawn\"\n{sky_name}}}\n");
    let rendermode = opts
        .brush_rendermode
        .map_or(String::new(), |v| format!("\"rendermode\" \"{v}\"\n"));
    ents += &format!(
        "{{\n\"classname\" \"{}\"\n\"model\" \"*1\"\n{rendermode}\"origin\" \"{}\"\n\"angles\" \"{}\"\n}}\n",
        opts.brush_class, opts.brush.0, opts.brush.1
    );
    for (origin, angles) in &opts.spawns {
        ents += &format!(
            "{{\n\"classname\" \"info_player_teamspawn\"\n\"origin\" \"{origin}\"\n\"angles\" \"{angles}\"\n}}\n"
        );
    }
    for body in &opts.entities {
        ents += &format!("{{\n{body}\n}}\n");
    }
    let mut ents = ents.into_bytes();
    ents.push(0);
    let mut empty_zip = b"PK\x05\x06".to_vec();
    empty_zip.extend_from_slice(&[0; 18]);
    let mut lumps: Vec<(usize, Vec<u8>)> = vec![
        (0, ents),
        (1, planes),
        (2, texdata),
        (3, verts),
        (5, nodes),
        (6, texinfo),
        (7, faces),
        (10, leaves(opts)),
        (12, edges),
        (13, surf),
        (14, models),
        (40, opts.pakfile.clone().unwrap_or(empty_zip)),
        (43, strdata),
        (44, table),
    ];
    if let Some(lighting) = &opts.lighting {
        lumps.insert(7, (8, lighting.clone()));
    }
    if let Some(hdr_lighting) = &opts.hdr_lighting {
        lumps.push((53, hdr_lighting.clone()));
    }
    if opts.hdr_only || opts.hdr_lighting.is_some() {
        lumps.push((58, faces_hdr));
    }
    // Lumps follow the header in index order, each padded to 4 bytes, then the game lump, whose
    // `sprp` entry points at its own absolute offset.
    let header_len = 8 + 64 * 16 + 4;
    let mut dirs = [(0i32, 0i32, 0i32); 64];
    let mut body = Vec::new();
    let mut place = |index: usize, data: &[u8], body: &mut Vec<u8>| {
        let version = if index == 10 { opts.leaf_version } else { 0 };
        dirs[index] = ((header_len + body.len()) as i32, data.len() as i32, version);
        body.extend_from_slice(data);
        body.resize(body.len().next_multiple_of(4), 0);
    };
    for (index, data) in &lumps {
        place(*index, data, &mut body);
    }
    let sprp_offset = (header_len + body.len() + 4 + 16) as i32;
    let sprp = static_props(opts);
    let mut game = Vec::new();
    i32s(&mut game, &[1, i32::from_be_bytes(*b"sprp")]);
    game.extend_from_slice(&0u16.to_le_bytes());
    game.extend_from_slice(&10u16.to_le_bytes());
    i32s(&mut game, &[sprp_offset, sprp.len() as i32]);
    game.extend_from_slice(&sprp);
    place(35, &game, &mut body);
    let mut out = b"VBSP".to_vec();
    i32s(&mut out, &[20]);
    for (offset, len, version) in dirs {
        i32s(&mut out, &[offset, len, version, 0]);
    }
    i32s(&mut out, &[1]);
    out.extend_from_slice(&body);
    out
}

// One zeroed leaf (water id 0, so the default map stays byte-identical), or the split's two
// with water id -1. Fields fill 30 bytes, padded to 32 (v1) or 56 (v0's ambient cube).
fn leaves(opts: &BspOptions) -> Vec<u8> {
    let size = if opts.leaf_version == 1 { 32 } else { 56 };
    let Some(split) = &opts.split else {
        return vec![0; size];
    };
    let mut out = Vec::new();
    for (contents, cluster, area) in [(0, 1, 1), (i32::from(split.back_solid), 0, 2)] {
        let start = out.len();
        i32s(&mut out, &[contents]);
        i16s(&mut out, &[cluster, area, 0, 0, 0, 0, 0, 0]);
        u16s(&mut out, &[0, 0, 0, 0]);
        i16s(&mut out, &[-1]);
        out.resize(start + size, 0);
    }
    out
}

// The sprp v10 body: the model dictionary as 128-byte NUL-padded names, the leaf list, then
// one 72-byte record per prop.
fn static_props(opts: &BspOptions) -> Vec<u8> {
    let mut dict: Vec<&str> = Vec::new();
    for prop in &opts.props {
        if !dict.contains(&prop.model) {
            dict.push(prop.model);
        }
    }
    let mut out = Vec::new();
    i32s(&mut out, &[dict.len() as i32]);
    for name in &dict {
        let mut field = name.as_bytes().to_vec();
        field.resize(128, 0);
        out.extend_from_slice(&field);
    }
    i32s(&mut out, &[opts.prop_leaves.len() as i32]);
    u16s(&mut out, &opts.prop_leaves);
    i32s(&mut out, &[opts.props.len() as i32]);
    for prop in &opts.props {
        let model = dict.iter().position(|m| *m == prop.model).unwrap_or(0) as u16;
        f32s(&mut out, &prop.origin);
        f32s(&mut out, &prop.angles);
        u16s(&mut out, &[model, prop.first_leaf, prop.leaf_count]);
        // Solid type none, then the low byte of the flags.
        out.extend_from_slice(&[0, prop.flags as u8]);
        i32s(&mut out, &[prop.skin]);
        // Fade distances, lighting origin, forced fade scale.
        f32s(&mut out, &[0.0; 6]);
        // DX levels, then the flags and the lightmap resolution.
        u16s(&mut out, &[0, 0]);
        out.extend_from_slice(&prop.flags.to_le_bytes());
        u16s(&mut out, &[0, 0]);
    }
    out
}

/// A 1072-byte HL2DEMO header naming `map`, `playback_seconds` long.
pub fn demo_header(map: &str, playback_seconds: f32) -> Vec<u8> {
    let mut out = b"HL2DEMO\0".to_vec();
    i32s(&mut out, &[3, 24]);
    for text in ["127.0.0.1:27015", "player", map, "tf"] {
        let mut field = text.as_bytes().to_vec();
        field.resize(260, 0);
        out.extend_from_slice(&field);
    }
    f32s(&mut out, &[playback_seconds]);
    i32s(&mut out, &[(playback_seconds * 66.0) as i32, 1000, 0]);
    out
}
