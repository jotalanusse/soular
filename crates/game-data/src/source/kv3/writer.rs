use super::{
    AUXILIARY, Compression, GENERIC_FORMAT, LZ4_FRAME_SIZE_BYTES, MAIN, TRAILER, VERSION_FIVE,
};

pub(super) const TOTAL_SIZE_POSITION_BYTES: usize = 48;
pub(super) const MAIN_SIZE_POSITION_BYTES: usize = 80;

#[derive(Clone, Debug)]
pub(in crate::source) struct Node {
    id: u8,
    flag: Option<u8>,
    body: Body,
}

#[derive(Clone, Debug)]
pub(in crate::source) enum Body {
    Nothing,
    Lane(usize, Vec<u8>),
    String(&'static str),
    Blob(Vec<u8>),
    Array(Vec<Node>),
    Object(Vec<(&'static str, Node)>),
}

#[derive(Debug, Default)]
struct Buffers {
    lanes: [[Vec<u8>; 4]; 2],
    strings: Vec<&'static str>,
    object_lengths: Vec<u8>,
    object_total: usize,
    types: Vec<u8>,
    blob_lengths: Vec<u8>,
    blobs: Vec<u8>,
    blob_total: usize,
}

impl Buffers {
    fn write_type(&mut self, node: &Node) {
        self.types
            .push(node.id | if node.flag.is_some() { 0x80 } else { 0 });
        self.types.extend(node.flag);
    }

    fn write_body(&mut self, node: &Node, lane: usize) {
        match &node.body {
            Body::Nothing => {}
            Body::Lane(width_index, bytes) => self.lanes[lane][*width_index].extend(bytes),
            Body::String(value) => self.write_string(value),
            Body::Blob(bytes) => {
                self.blob_lengths.extend(word(bytes.len()));
                self.blobs.extend(bytes);
                self.blob_total += 1;
            }
            Body::Array(elements) => {
                if node.id == 24 || node.id == 25 {
                    self.lanes[MAIN][0].push(u8::try_from(elements.len()).unwrap());
                } else {
                    self.lanes[MAIN][2].extend(word(elements.len()));
                }
                let element_lane = if node.id == 25 { AUXILIARY } else { MAIN };
                if node.id != 8
                    && let Some(first) = elements.first()
                {
                    self.write_type(first);
                }
                for element in elements {
                    if node.id == 8 {
                        self.write_type(element);
                    }
                    self.write_body(element, element_lane);
                }
            }
            Body::Object(members) => {
                self.object_lengths.extend(word(members.len()));
                self.object_total += 1;
                for (name, member) in members {
                    self.write_type(member);
                    self.write_string(name);
                    self.write_body(member, MAIN);
                }
            }
        }
    }

    fn write_string(&mut self, value: &'static str) {
        let id = if value.is_empty() {
            -1
        } else {
            let index = self
                .strings
                .iter()
                .position(|known| *known == value)
                .unwrap_or_else(|| {
                    self.strings.push(value);
                    self.strings.len() - 1
                });
            i32::try_from(index).unwrap()
        };
        self.lanes[MAIN][2].extend(id.to_le_bytes());
    }
}

pub(in crate::source) fn node(id: u8, body: Body) -> Node {
    Node {
        id,
        flag: None,
        body,
    }
}

pub(in crate::source) fn constant(id: u8) -> Node {
    node(id, Body::Nothing)
}

pub(in crate::source) fn lane(id: u8, width_index: usize, bytes: impl Into<Vec<u8>>) -> Node {
    node(id, Body::Lane(width_index, bytes.into()))
}

pub(in crate::source) fn tagged(flag: u8, node: Node) -> Node {
    Node {
        flag: Some(flag),
        ..node
    }
}

pub(in crate::source) fn encode_uncompressed(root: &Node) -> Vec<u8> {
    encode(root, Compression::Uncompressed)
}

pub(super) fn encode(root: &Node, compression: Compression) -> Vec<u8> {
    let mut buffers = Buffers::default();
    buffers.write_type(root);
    buffers.write_body(root, MAIN);
    let [auxiliary_values, main_lanes] = buffers.lanes;
    let mut auxiliary_lanes = auxiliary_values;
    let mut string_bytes = Vec::new();
    for string in &buffers.strings {
        string_bytes.extend(string.as_bytes());
        string_bytes.push(0);
    }
    auxiliary_lanes[0].splice(0..0, string_bytes);
    auxiliary_lanes[2].splice(0..0, word(buffers.strings.len()));
    let auxiliary = aligned_lanes(Vec::new(), &auxiliary_lanes);
    let mut main = aligned_lanes(buffers.object_lengths, &main_lanes);
    main.extend(&buffers.types);
    main.extend(&buffers.blob_lengths);
    main.extend(TRAILER.to_le_bytes());

    let (compression_id, frame_size_bytes) = match compression {
        Compression::Uncompressed => (0_u32, 0),
        Compression::Lz4 => (1, LZ4_FRAME_SIZE_BYTES),
        Compression::Zstandard => (2, 0),
    };
    let compress = |buffer: &[u8]| match compression {
        Compression::Uncompressed => buffer.to_vec(),
        Compression::Lz4 => lz4_flex::block::compress(buffer),
        Compression::Zstandard => zstd::bulk::compress(buffer, 3).unwrap(),
    };
    let auxiliary_source = compress(&auxiliary);
    let main_source = compress(&main);
    let blob_source = match compression {
        Compression::Zstandard if !buffers.blobs.is_empty() => compress(&buffers.blobs),
        Compression::Uncompressed | Compression::Lz4 | Compression::Zstandard => {
            buffers.blobs.clone()
        }
    };
    let compressed_size = |source: &[u8]| {
        if matches!(compression, Compression::Uncompressed) {
            0
        } else {
            source.len()
        }
    };
    let lane_total =
        |lanes: &[Vec<u8>; 4], width_index: usize| lanes[width_index].len() >> width_index;

    let mut file = Vec::new();
    file.extend(VERSION_FIVE.to_le_bytes());
    file.extend(GENERIC_FORMAT);
    file.extend(compression_id.to_le_bytes());
    file.extend(0_u16.to_le_bytes());
    file.extend(frame_size_bytes.to_le_bytes());
    for value in [
        lane_total(&auxiliary_lanes, 0),
        lane_total(&auxiliary_lanes, 2),
        lane_total(&auxiliary_lanes, 3),
        buffers.types.len(),
        0,
        auxiliary.len() + main.len(),
        auxiliary_source.len() + main_source.len() + blob_source.len(),
        buffers.blob_total,
        buffers.blobs.len(),
        lane_total(&auxiliary_lanes, 1),
        0,
        auxiliary.len(),
        compressed_size(&auxiliary_source),
        main.len(),
        compressed_size(&main_source),
        lane_total(&main_lanes, 0),
        lane_total(&main_lanes, 1),
        lane_total(&main_lanes, 2),
        lane_total(&main_lanes, 3),
        0,
        buffers.object_total,
        0,
        0,
    ] {
        file.extend(word(value));
    }
    file.extend(auxiliary_source);
    file.extend(main_source);
    file.extend(blob_source);
    if buffers.blob_total > 0 {
        file.extend(TRAILER.to_le_bytes());
    }
    file
}

pub(in crate::source) fn set_word(bytes: &mut [u8], position_bytes: usize, value: usize) {
    bytes[position_bytes..position_bytes + 4].copy_from_slice(&word(value));
}

pub(in crate::source) fn word(value: usize) -> [u8; 4] {
    u32::try_from(value).unwrap().to_le_bytes()
}

fn aligned_lanes(mut buffer: Vec<u8>, lanes: &[Vec<u8>; 4]) -> Vec<u8> {
    for (width_index, lane) in lanes.iter().enumerate() {
        if lane.is_empty() {
            continue;
        }
        buffer.resize(buffer.len().next_multiple_of(1 << width_index), 0);
        buffer.extend(lane);
    }
    buffer
}
