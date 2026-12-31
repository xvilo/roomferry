//! The property tables that describe the device to Core Audio.

use crate::{CHANNELS, DEVICE, INPUT, OUTPUT, PERIOD, PLUGIN, RATE};

pub const fn code(s: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*s)
}

pub const SCOPE_GLOBAL: u32 = code(b"glob");
pub const SCOPE_INPUT: u32 = code(b"inpt");
pub const SCOPE_OUTPUT: u32 = code(b"outp");

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// Returned as a CFString.
    Text(&'static str),
    Scalar(Vec<u8>),
    /// Callers may ask for fewer elements than exist.
    List {
        element: usize,
        bytes: Vec<u8>,
    },
}

impl Value {
    pub fn size(&self) -> usize {
        match self {
            Value::Text(_) => size_of::<*const u8>(),
            Value::Scalar(bytes) | Value::List { bytes, .. } => bytes.len(),
        }
    }
}

fn int(v: u32) -> Value {
    Value::Scalar(v.to_ne_bytes().into())
}

fn ids(v: &[u32]) -> Value {
    Value::List {
        element: 4,
        bytes: v.iter().flat_map(|v| v.to_ne_bytes()).collect(),
    }
}

/// AudioStreamBasicDescription: packed 32-bit float PCM.
fn format() -> Vec<u8> {
    let frame = (CHANNELS * 4) as u32;
    let mut b = f64::from(RATE).to_ne_bytes().to_vec();
    let float_packed = 1 | 8;
    for v in [
        code(b"lpcm"),
        float_packed,
        frame,
        1,
        frame,
        CHANNELS as u32,
        32,
        0,
    ] {
        b.extend(v.to_ne_bytes());
    }
    b
}

fn rate_range() -> Vec<u8> {
    [f64::from(RATE); 2]
        .iter()
        .flat_map(|r| r.to_ne_bytes())
        .collect()
}

/// `None` means the object does not have the property.
pub fn get(object: u32, selector: u32, scope: u32, running: bool) -> Option<Value> {
    let streams = |scope| match scope {
        SCOPE_INPUT => vec![INPUT],
        SCOPE_OUTPUT => vec![OUTPUT],
        _ => vec![INPUT, OUTPUT],
    };
    Some(match (object, &selector.to_be_bytes()) {
        (PLUGIN..=OUTPUT, b"bcls") => int(code(b"aobj")),
        (PLUGIN, b"clas") => int(code(b"aplg")),
        (DEVICE, b"clas") => int(code(b"adev")),
        (INPUT | OUTPUT, b"clas") => int(code(b"astr")),
        (PLUGIN, b"stdv") => int(0),
        (DEVICE, b"stdv") => int(PLUGIN),
        (INPUT | OUTPUT, b"stdv") => int(DEVICE),
        (PLUGIN | DEVICE, b"lmak") => Value::Text("RoomFerry"),

        (PLUGIN, b"ownd" | b"dev#") => ids(&[DEVICE]),
        (PLUGIN, b"box#" | b"clk#") => ids(&[]),
        (PLUGIN, b"rsrc") => Value::Text(""),

        (DEVICE, b"lnam") => Value::Text("RoomFerry"),
        (DEVICE, b"uid ") => Value::Text(DEVICE_UID),
        (DEVICE, b"muid") => Value::Text("RoomFerryDevice_Model"),
        (DEVICE, b"ownd" | b"stm#") => ids(&streams(scope)),
        (DEVICE, b"tran") => int(code(b"virt")),
        (DEVICE, b"akin") => ids(&[DEVICE]),
        (DEVICE, b"clkd") => int(0),
        (DEVICE, b"livn") => int(1),
        (DEVICE, b"goin") => int(running as u32),
        // Offer it as an output, but never as the default microphone.
        (DEVICE, b"dflt" | b"sflt") => int((scope != SCOPE_INPUT) as u32),
        (DEVICE | INPUT | OUTPUT, b"ltnc") => int(0),
        (DEVICE, b"saft") => int(0),
        (DEVICE, b"ctrl") => ids(&[]),
        (DEVICE, b"nsrt") => Value::Scalar(f64::from(RATE).to_ne_bytes().into()),
        (DEVICE, b"nsr#") => Value::List {
            element: 16,
            bytes: rate_range(),
        },
        (DEVICE, b"hidn") => int(0),
        (DEVICE, b"dch2") => {
            Value::Scalar([1u32, 2].iter().flat_map(|c| c.to_ne_bytes()).collect())
        }
        (DEVICE, b"srnd") => {
            // AudioChannelLayout with explicit left and right descriptions.
            let mut layout = vec![0u32, 0, CHANNELS as u32];
            for label in [1, 2] {
                layout.extend([label, 0, 0, 0, 0]);
            }
            Value::Scalar(layout.iter().flat_map(|v| v.to_ne_bytes()).collect())
        }
        (DEVICE, b"ring") => int(PERIOD),

        (INPUT | OUTPUT, b"ownd") => ids(&[]),
        (INPUT, b"lnam") => Value::Text("RoomFerry Input"),
        (OUTPUT, b"lnam") => Value::Text("RoomFerry Output"),
        (INPUT | OUTPUT, b"sact") => int(1),
        (INPUT | OUTPUT, b"sdir") => int((object == INPUT) as u32),
        (INPUT, b"term") => int(code(b"micr")),
        (OUTPUT, b"term") => int(code(b"spkr")),
        (INPUT | OUTPUT, b"schn") => int(1),
        (INPUT | OUTPUT, b"sfmt" | b"pft ") => Value::Scalar(format()),
        (INPUT | OUTPUT, b"sfma" | b"pfta") => {
            // AudioStreamRangedDescription: a format plus its rate range.
            let bytes = [format(), rate_range()].concat();
            Value::List {
                element: bytes.len(),
                bytes,
            }
        }
        _ => return None,
    })
}

/// The format and rate are fixed, but hosts expect to be able to set them.
pub fn is_settable(object: u32, selector: u32) -> bool {
    matches!(
        (object, &selector.to_be_bytes()),
        (DEVICE, b"nsrt") | (INPUT | OUTPUT, b"sfmt" | b"pft " | b"sact")
    )
}

pub const DEVICE_UID: &str = "RoomFerryDevice_UID";

#[cfg(test)]
mod tests {
    use super::*;

    fn size(object: u32, selector: &[u8; 4], scope: u32) -> usize {
        get(object, code(selector), scope, false).unwrap().size()
    }

    #[test]
    fn struct_sizes_match_core_audio() {
        assert_eq!(size(OUTPUT, b"sfmt", SCOPE_GLOBAL), 40); // AudioStreamBasicDescription
        assert_eq!(size(OUTPUT, b"pfta", SCOPE_GLOBAL), 56); // AudioStreamRangedDescription
        assert_eq!(size(DEVICE, b"nsr#", SCOPE_GLOBAL), 16); // AudioValueRange
        assert_eq!(size(DEVICE, b"srnd", SCOPE_GLOBAL), 12 + 2 * 20); // AudioChannelLayout
    }

    #[test]
    fn streams_depend_on_scope() {
        assert_eq!(size(DEVICE, b"stm#", SCOPE_GLOBAL), 8);
        assert_eq!(
            get(DEVICE, code(b"stm#"), SCOPE_INPUT, false),
            Some(ids(&[INPUT]))
        );
        assert_eq!(
            get(DEVICE, code(b"stm#"), SCOPE_OUTPUT, false),
            Some(ids(&[OUTPUT]))
        );
        assert_eq!(get(DEVICE, code(b"dflt"), SCOPE_INPUT, false), Some(int(0)));
    }

    #[test]
    fn unknown_objects_and_properties() {
        assert_eq!(get(9, code(b"clas"), SCOPE_GLOBAL, false), None);
        assert_eq!(get(9, code(b"sdir"), SCOPE_GLOBAL, false), None);
        assert_eq!(get(DEVICE, code(b"nope"), SCOPE_GLOBAL, false), None);
    }
}
