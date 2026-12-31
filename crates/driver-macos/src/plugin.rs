//! The C interface from <CoreAudio/AudioServerPlugIn.h>, declared by hand.

use std::{
    ffi::{CString, c_char, c_void},
    ptr,
    sync::{
        Mutex,
        atomic::{AtomicU32, AtomicU64, Ordering},
    },
};

use crate::{
    CHANNELS, DEVICE, INPUT, OUTPUT, PERIOD, PLUGIN, RATE,
    properties::{DEVICE_UID, Value, code, get, is_settable},
    ring::Ring,
};

type Ref = *mut c_void;
type Status = i32;

const OK: Status = 0;
const BAD_OBJECT: Status = code(b"!obj") as i32;
const UNKNOWN_PROPERTY: Status = code(b"who?") as i32;
const BAD_SIZE: Status = code(b"!siz") as i32;
const UNSUPPORTED: Status = code(b"unop") as i32;
const NO_INTERFACE: Status = 0x8000_0004_u32 as i32;

const READ_INPUT: u32 = code(b"read");
const WRITE_MIX: u32 = code(b"rite");

type Uuid = [u8; 16];
const IUNKNOWN: Uuid = 0x00000000_0000_0000_C000_000000000046_u128.to_be_bytes();
const PLUGIN_TYPE: Uuid = 0x443ABAB8_E7B3_491A_B985_BEB9187030DB_u128.to_be_bytes();
const DRIVER_INTERFACE: Uuid = 0xEEA5773D_CC43_49F1_8E00_8F96E7D23B17_u128.to_be_bytes();

/// CFUUIDBytes; a struct so it is passed by value like in C.
#[repr(C)]
#[derive(Clone, Copy)]
struct UuidBytes {
    bytes: Uuid,
}

#[repr(C)]
struct Address {
    selector: u32,
    scope: u32,
    element: u32,
}

#[repr(C)]
struct TimeStamp {
    sample_time: f64,
    host_time: u64,
    rate_scalar: f64,
    word_clock_time: u64,
    smpte: [u32; 6],
    flags: u32,
    reserved: u32,
}

#[repr(C)]
struct CycleInfo {
    counter: u64,
    nominal_frames: u32,
    current: TimeStamp,
    input: TimeStamp,
    output: TimeStamp,
    main_ticks_per_frame: f64,
    device_ticks_per_frame: f64,
}

#[repr(C)]
struct Timebase {
    numer: u32,
    denom: u32,
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFUUIDGetUUIDBytes(uuid: *const c_void) -> UuidBytes;
    fn CFStringCreateWithCString(
        allocator: *const c_void,
        text: *const c_char,
        encoding: u32,
    ) -> *const c_void;
    fn CFEqual(a: *const c_void, b: *const c_void) -> u8;
    fn CFRelease(object: *const c_void);
}

unsafe extern "C" {
    fn mach_absolute_time() -> u64;
    fn mach_timebase_info(info: *mut Timebase) -> i32;
}

#[repr(C)]
struct Interface {
    reserved: usize,
    query_interface: unsafe extern "C" fn(Ref, UuidBytes, *mut Ref) -> Status,
    add_ref: extern "C" fn(Ref) -> u32,
    release: extern "C" fn(Ref) -> u32,
    initialize: extern "C" fn(Ref, *const c_void) -> Status,
    create_device: extern "C" fn(Ref, *const c_void, *const c_void, *mut u32) -> Status,
    destroy_device: extern "C" fn(Ref, u32) -> Status,
    add_client: extern "C" fn(Ref, u32, *const c_void) -> Status,
    remove_client: extern "C" fn(Ref, u32, *const c_void) -> Status,
    perform_change: extern "C" fn(Ref, u32, u64, *mut c_void) -> Status,
    abort_change: extern "C" fn(Ref, u32, u64, *mut c_void) -> Status,
    has_property: unsafe extern "C" fn(Ref, u32, i32, *const Address) -> u8,
    is_settable: unsafe extern "C" fn(Ref, u32, i32, *const Address, *mut u8) -> Status,
    get_size:
        unsafe extern "C" fn(Ref, u32, i32, *const Address, u32, *const c_void, *mut u32) -> Status,
    get_data: unsafe extern "C" fn(
        Ref,
        u32,
        i32,
        *const Address,
        u32,
        *const c_void,
        u32,
        *mut u32,
        *mut c_void,
    ) -> Status,
    set_data: unsafe extern "C" fn(
        Ref,
        u32,
        i32,
        *const Address,
        u32,
        *const c_void,
        u32,
        *const c_void,
    ) -> Status,
    start_io: extern "C" fn(Ref, u32, u32) -> Status,
    stop_io: extern "C" fn(Ref, u32, u32) -> Status,
    zero_time_stamp: unsafe extern "C" fn(Ref, u32, u32, *mut f64, *mut u64, *mut u64) -> Status,
    will_do: unsafe extern "C" fn(Ref, u32, u32, u32, *mut u8, *mut u8) -> Status,
    begin_io: extern "C" fn(Ref, u32, u32, u32, u32, *const CycleInfo) -> Status,
    do_io: unsafe extern "C" fn(
        Ref,
        u32,
        u32,
        u32,
        u32,
        u32,
        *const CycleInfo,
        *mut c_void,
        *mut c_void,
    ) -> Status,
    end_io: extern "C" fn(Ref, u32, u32, u32, u32, *const CycleInfo) -> Status,
}

static INTERFACE: Interface = Interface {
    reserved: 0,
    query_interface,
    add_ref,
    release,
    initialize,
    create_device,
    destroy_device,
    add_client,
    remove_client: add_client,
    perform_change,
    abort_change: perform_change,
    has_property,
    is_settable: settable,
    get_size,
    get_data,
    set_data,
    start_io,
    stop_io,
    zero_time_stamp,
    will_do,
    begin_io,
    do_io,
    end_io: begin_io,
};

/// COM objects are pointers to a vtable pointer. There is one, and it lives forever.
#[repr(transparent)]
struct Driver(#[allow(dead_code, reason = "read by coreaudiod")] &'static Interface);
static DRIVER: Driver = Driver(&INTERFACE);

static RING: Ring = Ring::new();
/// Number of clients doing IO. The lock orders starting and stopping.
static RUNNING: Mutex<u32> = Mutex::new(0);
static RUNNING_NOW: AtomicU32 = AtomicU32::new(0);
/// Host time of sample zero.
static ANCHOR: AtomicU64 = AtomicU64::new(0);

fn driver_ref() -> Ref {
    ptr::from_ref(&DRIVER).cast_mut().cast()
}

/// Named in the bundle's Info.plist as the CFPlugIn factory.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn RoomFerryDriver_Create(
    _allocator: *const c_void,
    requested: *const c_void,
) -> *mut c_void {
    if unsafe { CFUUIDGetUUIDBytes(requested) }.bytes == PLUGIN_TYPE {
        driver_ref()
    } else {
        ptr::null_mut()
    }
}

unsafe extern "C" fn query_interface(_: Ref, id: UuidBytes, out: *mut Ref) -> Status {
    if id.bytes == IUNKNOWN || id.bytes == DRIVER_INTERFACE {
        unsafe { *out = driver_ref() };
        OK
    } else {
        unsafe { *out = ptr::null_mut() };
        NO_INTERFACE
    }
}

extern "C" fn add_ref(_: Ref) -> u32 {
    1
}

extern "C" fn release(_: Ref) -> u32 {
    1
}

extern "C" fn initialize(_: Ref, _host: *const c_void) -> Status {
    OK
}

extern "C" fn create_device(_: Ref, _: *const c_void, _: *const c_void, _: *mut u32) -> Status {
    UNSUPPORTED
}

extern "C" fn destroy_device(_: Ref, _: u32) -> Status {
    UNSUPPORTED
}

extern "C" fn add_client(_: Ref, device: u32, _: *const c_void) -> Status {
    if device == DEVICE { OK } else { BAD_OBJECT }
}

extern "C" fn perform_change(_: Ref, _: u32, _: u64, _: *mut c_void) -> Status {
    OK
}

unsafe fn lookup(object: u32, address: *const Address) -> Result<Value, Status> {
    let address = unsafe { &*address };
    if !(PLUGIN..=OUTPUT).contains(&object) {
        return Err(BAD_OBJECT);
    }
    // Asked for with a UID as the qualifier; `get_data` fills in the answer.
    if object == PLUGIN && address.selector == code(b"uidd") {
        return Ok(Value::Scalar(DEVICE.to_ne_bytes().into()));
    }
    let running = RUNNING_NOW.load(Ordering::Relaxed) > 0;
    get(object, address.selector, address.scope, running).ok_or(UNKNOWN_PROPERTY)
}

unsafe extern "C" fn has_property(_: Ref, object: u32, _: i32, address: *const Address) -> u8 {
    unsafe { lookup(object, address) }.is_ok() as u8
}

unsafe extern "C" fn settable(
    _: Ref,
    object: u32,
    _: i32,
    address: *const Address,
    out: *mut u8,
) -> Status {
    match unsafe { lookup(object, address) } {
        Ok(_) => {
            unsafe { *out = is_settable(object, (*address).selector) as u8 };
            OK
        }
        Err(e) => e,
    }
}

unsafe extern "C" fn get_size(
    _: Ref,
    object: u32,
    _: i32,
    address: *const Address,
    _: u32,
    _: *const c_void,
    out: *mut u32,
) -> Status {
    match unsafe { lookup(object, address) } {
        Ok(value) => {
            unsafe { *out = value.size() as u32 };
            OK
        }
        Err(e) => e,
    }
}

fn cf_string(text: &str) -> *const c_void {
    const UTF8: u32 = 0x0800_0100;
    let text = CString::new(text).expect("no NUL in property text");
    unsafe { CFStringCreateWithCString(ptr::null(), text.as_ptr(), UTF8) }
}

unsafe extern "C" fn get_data(
    _: Ref,
    object: u32,
    _: i32,
    address: *const Address,
    qualifier_size: u32,
    qualifier: *const c_void,
    capacity: u32,
    out_size: *mut u32,
    out: *mut c_void,
) -> Status {
    let value = match unsafe { lookup(object, address) } {
        Ok(value) => value,
        Err(e) => return e,
    };
    let capacity = capacity as usize;
    if object == PLUGIN && unsafe { (*address).selector } == code(b"uidd") {
        if qualifier_size as usize != size_of::<*const c_void>()
            || qualifier.is_null()
            || capacity < 4
        {
            return BAD_SIZE;
        }
        let known = cf_string(DEVICE_UID);
        unsafe {
            let wanted = qualifier.cast::<*const c_void>().read();
            let found = !wanted.is_null() && CFEqual(wanted, known) != 0;
            CFRelease(known);
            out.cast::<u32>().write(if found { DEVICE } else { 0 });
            *out_size = 4;
        }
        return OK;
    }
    let bytes = match value {
        Value::Text(text) => {
            if capacity < size_of::<*const c_void>() {
                return BAD_SIZE;
            }
            // The caller owns and releases the string.
            unsafe {
                out.cast::<*const c_void>().write(cf_string(text));
                *out_size = size_of::<*const c_void>() as u32;
            }
            return OK;
        }
        Value::Scalar(bytes) => {
            if capacity < bytes.len() {
                return BAD_SIZE;
            }
            bytes
        }
        Value::List { element, mut bytes } => {
            bytes.truncate(capacity / element * element);
            bytes
        }
    };
    unsafe {
        ptr::copy_nonoverlapping(bytes.as_ptr(), out.cast(), bytes.len());
        *out_size = bytes.len() as u32;
    }
    OK
}

unsafe extern "C" fn set_data(
    _: Ref,
    object: u32,
    _: i32,
    address: *const Address,
    _: u32,
    _: *const c_void,
    size: u32,
    data: *const c_void,
) -> Status {
    let value = match unsafe { lookup(object, address) } {
        Ok(value) => value,
        Err(e) => return e,
    };
    let Value::Scalar(current) = value else {
        return UNSUPPORTED;
    };
    if !is_settable(object, unsafe { (*address).selector }) {
        return UNSUPPORTED;
    }
    if size as usize != current.len() {
        return BAD_SIZE;
    }
    // There is only one format, so only setting it to itself can succeed.
    let new = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), current.len()) };
    if new == current { OK } else { UNSUPPORTED }
}

extern "C" fn start_io(_: Ref, device: u32, _: u32) -> Status {
    if device != DEVICE {
        return BAD_OBJECT;
    }
    let mut running = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
    if *running == 0 {
        RING.reset();
        ANCHOR.store(unsafe { mach_absolute_time() }, Ordering::Release);
    }
    *running += 1;
    RUNNING_NOW.store(*running, Ordering::Relaxed);
    OK
}

extern "C" fn stop_io(_: Ref, device: u32, _: u32) -> Status {
    if device != DEVICE {
        return BAD_OBJECT;
    }
    let mut running = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
    *running = running.saturating_sub(1);
    RUNNING_NOW.store(*running, Ordering::Relaxed);
    OK
}

fn ticks_per_period() -> f64 {
    static CACHE: AtomicU64 = AtomicU64::new(0);
    let cached = CACHE.load(Ordering::Relaxed);
    if cached != 0 {
        return f64::from_bits(cached);
    }
    let mut base = Timebase { numer: 1, denom: 1 };
    unsafe { mach_timebase_info(&mut base) };
    let ticks_per_second = 1e9 * f64::from(base.denom) / f64::from(base.numer);
    let ticks = ticks_per_second * f64::from(PERIOD) / f64::from(RATE);
    CACHE.store(ticks.to_bits(), Ordering::Relaxed);
    ticks
}

unsafe extern "C" fn zero_time_stamp(
    _: Ref,
    device: u32,
    _: u32,
    sample: *mut f64,
    host: *mut u64,
    seed: *mut u64,
) -> Status {
    if device != DEVICE {
        return BAD_OBJECT;
    }
    let anchor = ANCHOR.load(Ordering::Acquire);
    let elapsed = unsafe { mach_absolute_time() }.saturating_sub(anchor) as f64;
    let periods = (elapsed / ticks_per_period()).floor();
    unsafe {
        *sample = periods * f64::from(PERIOD);
        *host = anchor + (periods * ticks_per_period()) as u64;
        *seed = 1;
    }
    OK
}

unsafe extern "C" fn will_do(
    _: Ref,
    _: u32,
    _: u32,
    operation: u32,
    does: *mut u8,
    in_place: *mut u8,
) -> Status {
    unsafe {
        *does = matches!(operation, READ_INPUT | WRITE_MIX) as u8;
        *in_place = 1;
    }
    OK
}

extern "C" fn begin_io(_: Ref, _: u32, _: u32, _: u32, _: u32, _: *const CycleInfo) -> Status {
    OK
}

unsafe extern "C" fn do_io(
    _: Ref,
    _: u32,
    stream: u32,
    _: u32,
    operation: u32,
    frames: u32,
    cycle: *const CycleInfo,
    buffer: *mut c_void,
    _: *mut c_void,
) -> Status {
    let (cycle, samples) = (unsafe { &*cycle }, frames as usize * CHANNELS);
    match (operation, stream) {
        (READ_INPUT, INPUT) => {
            let out = unsafe { std::slice::from_raw_parts_mut(buffer.cast::<f32>(), samples) };
            RING.read(cycle.input.sample_time as i64, out);
        }
        (WRITE_MIX, OUTPUT) => {
            let audio = unsafe { std::slice::from_raw_parts(buffer.cast::<f32>(), samples) };
            RING.write(cycle.output.sample_time as i64, audio);
        }
        _ => {}
    }
    OK
}
