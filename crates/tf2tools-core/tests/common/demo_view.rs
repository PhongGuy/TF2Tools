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
            lighting: None,
            short_brush: false,
            hdr_only: false,
            short_faces_hdr: false,
            pakfile: None,
            hdr_lighting: None,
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
        record(&mut faces, floor && !opts.hdr_only, floor && opts.hdr_only);
        record(&mut faces_hdr, floor, false);
    }
    if opts.short_faces_hdr {
        faces_hdr.truncate(30);
    }
    let mut planes = Vec::new();
    f32s(&mut planes, &[0.0, 0.0, 1.0, 0.0]);
    i32s(&mut planes, &[2]);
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
    i32s(&mut nodes, &[0, -1, -1]);
    i16s(&mut nodes, &[0, 0, 0, 64, 64, 16]);
    nodes.extend_from_slice(&0u16.to_le_bytes());
    nodes.extend_from_slice(&3u16.to_le_bytes());
    i16s(&mut nodes, &[0, 0]);
    let mut ents = String::from("{\n\"classname\" \"worldspawn\"\n}\n");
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
        (10, vec![0; 56]),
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
    let mut dirs = [(0i32, 0i32); 64];
    let mut body = Vec::new();
    let mut place = |index: usize, data: &[u8], body: &mut Vec<u8>| {
        dirs[index] = ((header_len + body.len()) as i32, data.len() as i32);
        body.extend_from_slice(data);
        body.resize(body.len().next_multiple_of(4), 0);
    };
    for (index, data) in &lumps {
        place(*index, data, &mut body);
    }
    let sprp_offset = (header_len + body.len() + 4 + 16) as i32;
    let mut game = Vec::new();
    i32s(&mut game, &[1, i32::from_be_bytes(*b"sprp")]);
    game.extend_from_slice(&0u16.to_le_bytes());
    game.extend_from_slice(&10u16.to_le_bytes());
    i32s(&mut game, &[sprp_offset, 12, 0, 0, 0]);
    place(35, &game, &mut body);
    let mut out = b"VBSP".to_vec();
    i32s(&mut out, &[20]);
    for (offset, len) in dirs {
        i32s(&mut out, &[offset, len, 0, 0]);
    }
    i32s(&mut out, &[1]);
    out.extend_from_slice(&body);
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
