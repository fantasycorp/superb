//! The host's side of the COM objects a VST3 plugin is handed: the host
//! application, messages between a processor and its controller, the
//! component handler, state streams, parameter changes and event lists.

use std::cell::UnsafeCell;
use std::collections::HashMap;
use std::ffi::{c_void, CStr, CString};
use std::ptr;
use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use vst3::Steinberg::Vst::{
    Event, IAttributeList, IAttributeListTrait, IAttributeList_::AttrID, IComponentHandler,
    IComponentHandlerTrait, IEventList, IEventListTrait, IHostApplication, IHostApplicationTrait,
    IMessage, IMessageTrait, IParamValueQueue, IParamValueQueueTrait, IParameterChanges,
    IParameterChangesTrait, ParamID, ParamValue, String128, TChar,
};
use vst3::Steinberg::{
    int32, int64, kInternalError, kInvalidArgument, kResultFalse, kResultOk, tresult, uint32,
    FIDString, IBStream, IBStreamTrait, IBStream_::IStreamSeekMode_, TUID,
};
use vst3::{Class, ComWrapper, Interface};

use super::module::write_utf16;
use crate::primitives::realtime::spsc::{self, Consumer, Producer};

/// The name the host gives itself.
pub(crate) const HOST_NAME: &str = "Superb SDK";

/// Reads a 16-byte id behind a pointer.
///
/// # Safety
/// `id` points at 16 readable bytes.
unsafe fn read_guid(id: *const TUID) -> [u8; 16] {
    // SAFETY: guaranteed by the caller.
    unsafe { *id }.map(|c| c as u8)
}

/// Copies an attribute id into an owned key.
///
/// # Safety
/// `id` is null or a NUL-terminated string.
unsafe fn key(id: AttrID) -> Option<String> {
    if id.is_null() {
        return None;
    }
    // SAFETY: guaranteed by the caller.
    Some(unsafe { CStr::from_ptr(id) }.to_string_lossy().into_owned())
}

// ---------------------------------------------------------------------------
// Host application, messages, attributes
// ---------------------------------------------------------------------------

/// `IHostApplication`: the host's name, and the messages and attribute
/// lists a processor and its controller send each other.
pub(crate) struct HostApp;

impl Class for HostApp {
    type Interfaces = (IHostApplication,);
}

impl IHostApplicationTrait for HostApp {
    unsafe fn getName(&self, name: *mut String128) -> tresult {
        // SAFETY: the plugin passes a writable String128 or null.
        let Some(name) = (unsafe { name.as_mut() }) else {
            return kInvalidArgument;
        };
        write_utf16(name, HOST_NAME);
        kResultOk
    }

    unsafe fn createInstance(
        &self,
        cid: *mut TUID,
        iid: *mut TUID,
        obj: *mut *mut c_void,
    ) -> tresult {
        if cid.is_null() || iid.is_null() || obj.is_null() {
            return kInvalidArgument;
        }
        // SAFETY: the plugin passes two 16-byte ids and an out-pointer.
        let (cid, iid) = unsafe { (read_guid(cid), read_guid(iid)) };
        let made = if cid == IMessage::IID && iid == IMessage::IID {
            ComWrapper::new(Message::new())
                .to_com_ptr::<IMessage>()
                .map(|p| p.into_raw() as *mut c_void)
        } else if cid == IAttributeList::IID && iid == IAttributeList::IID {
            ComWrapper::new(AttributeList::default())
                .to_com_ptr::<IAttributeList>()
                .map(|p| p.into_raw() as *mut c_void)
        } else {
            None
        };
        // SAFETY: `obj` is the plugin's out-pointer (checked non-null); the
        // reference written to it is the plugin's to release.
        unsafe { *obj = made.unwrap_or(ptr::null_mut()) };
        if made.is_some() {
            kResultOk
        } else {
            kResultFalse
        }
    }
}

/// `IMessage`: an id and an attribute list.
pub(crate) struct Message {
    id: Mutex<Option<CString>>,
    attributes: ComWrapper<AttributeList>,
}

impl Message {
    fn new() -> Self {
        Self {
            id: Mutex::new(None),
            attributes: ComWrapper::new(AttributeList::default()),
        }
    }
}

impl Class for Message {
    type Interfaces = (IMessage,);
}

impl IMessageTrait for Message {
    unsafe fn getMessageID(&self) -> FIDString {
        // The string lives in the message until the id is set again.
        match self.id.lock() {
            Ok(id) => id.as_ref().map_or(ptr::null(), |id| id.as_ptr()),
            Err(_) => ptr::null(),
        }
    }

    unsafe fn setMessageID(&self, id: FIDString) {
        let id = if id.is_null() {
            None
        } else {
            // SAFETY: a non-null id is a NUL-terminated string.
            Some(unsafe { CStr::from_ptr(id) }.to_owned())
        };
        if let Ok(mut slot) = self.id.lock() {
            *slot = id;
        }
    }

    unsafe fn getAttributes(&self) -> *mut IAttributeList {
        // Borrowed, as VST3 hosts hand it out: no new reference.
        self.attributes
            .as_com_ref::<IAttributeList>()
            .map_or(ptr::null_mut(), |r| r.as_ptr())
    }
}

enum Attribute {
    Int(i64),
    Float(f64),
    Text(Vec<u16>),
    Binary(Vec<u8>),
}

/// `IAttributeList` over a map.
#[derive(Default)]
pub(crate) struct AttributeList {
    values: Mutex<HashMap<String, Attribute>>,
}

impl AttributeList {
    /// # Safety
    /// `id` is null or a NUL-terminated string.
    unsafe fn set(&self, id: AttrID, value: Attribute) -> tresult {
        // SAFETY: the caller's contract.
        let Some(key) = (unsafe { key(id) }) else {
            return kInvalidArgument;
        };
        match self.values.lock() {
            Ok(mut values) => {
                values.insert(key, value);
                kResultOk
            }
            Err(_) => kInternalError,
        }
    }

    /// # Safety
    /// As [`set`](Self::set).
    unsafe fn with<T>(&self, id: AttrID, read: impl FnOnce(&Attribute) -> Option<T>) -> Option<T> {
        // SAFETY: the caller's contract.
        let key = unsafe { key(id) }?;
        let values = self.values.lock().ok()?;
        values.get(&key).and_then(read)
    }
}

impl Class for AttributeList {
    type Interfaces = (IAttributeList,);
}

impl IAttributeListTrait for AttributeList {
    unsafe fn setInt(&self, id: AttrID, value: int64) -> tresult {
        // SAFETY: the plugin passes a valid id.
        unsafe { self.set(id, Attribute::Int(value)) }
    }

    unsafe fn getInt(&self, id: AttrID, value: *mut int64) -> tresult {
        // SAFETY: the plugin passes a valid id.
        let found = unsafe {
            self.with(id, |a| {
                if let Attribute::Int(v) = a {
                    Some(*v)
                } else {
                    None
                }
            })
        };
        match (found, value.is_null()) {
            (Some(v), false) => {
                // SAFETY: a non-null out-pointer from the plugin.
                unsafe { *value = v };
                kResultOk
            }
            _ => kResultFalse,
        }
    }

    unsafe fn setFloat(&self, id: AttrID, value: f64) -> tresult {
        // SAFETY: the plugin passes a valid id.
        unsafe { self.set(id, Attribute::Float(value)) }
    }

    unsafe fn getFloat(&self, id: AttrID, value: *mut f64) -> tresult {
        // SAFETY: the plugin passes a valid id.
        let found = unsafe {
            self.with(id, |a| {
                if let Attribute::Float(v) = a {
                    Some(*v)
                } else {
                    None
                }
            })
        };
        match (found, value.is_null()) {
            (Some(v), false) => {
                // SAFETY: a non-null out-pointer from the plugin.
                unsafe { *value = v };
                kResultOk
            }
            _ => kResultFalse,
        }
    }

    unsafe fn setString(&self, id: AttrID, string: *const TChar) -> tresult {
        if string.is_null() {
            return kInvalidArgument;
        }
        let mut text = Vec::new();
        // SAFETY: a non-null string from the plugin is NUL-terminated.
        unsafe {
            let mut at = string;
            while *at != 0 {
                text.push(*at);
                at = at.add(1);
            }
        }
        // SAFETY: the plugin passes a valid id.
        unsafe { self.set(id, Attribute::Text(text)) }
    }

    unsafe fn getString(&self, id: AttrID, string: *mut TChar, size_in_bytes: uint32) -> tresult {
        let room = size_in_bytes as usize / 2;
        if string.is_null() || room == 0 {
            return kInvalidArgument;
        }
        // SAFETY: the plugin passes a valid id, and a buffer of
        // `size_in_bytes` bytes.
        let copied = unsafe {
            self.with(id, |a| {
                let Attribute::Text(text) = a else {
                    return None;
                };
                let n = text.len().min(room - 1);
                ptr::copy_nonoverlapping(text.as_ptr(), string, n);
                *string.add(n) = 0;
                Some(())
            })
        };
        if copied.is_some() {
            kResultOk
        } else {
            kResultFalse
        }
    }

    unsafe fn setBinary(&self, id: AttrID, data: *const c_void, size_in_bytes: uint32) -> tresult {
        let bytes = if data.is_null() || size_in_bytes == 0 {
            Vec::new()
        } else {
            // SAFETY: the plugin passes `size_in_bytes` readable bytes.
            unsafe { std::slice::from_raw_parts(data as *const u8, size_in_bytes as usize) }
                .to_vec()
        };
        // SAFETY: the plugin passes a valid id.
        unsafe { self.set(id, Attribute::Binary(bytes)) }
    }

    unsafe fn getBinary(
        &self,
        id: AttrID,
        data: *mut *const c_void,
        size_in_bytes: *mut uint32,
    ) -> tresult {
        if data.is_null() || size_in_bytes.is_null() {
            return kInvalidArgument;
        }
        // The bytes stay in the list until the attribute is set again, as
        // VST3 hosts keep them.
        // SAFETY: the plugin passes a valid id and two out-pointers.
        let found = unsafe {
            self.with(id, |a| match a {
                Attribute::Binary(bytes) => Some((bytes.as_ptr() as *const c_void, bytes.len())),
                _ => None,
            })
        };
        match found {
            Some((p, len)) => {
                // SAFETY: checked non-null above.
                unsafe {
                    *data = p;
                    *size_in_bytes = len as uint32;
                }
                kResultOk
            }
            None => kResultFalse,
        }
    }
}

// ---------------------------------------------------------------------------
// Component handler
// ---------------------------------------------------------------------------

/// Something the controller did to a parameter, as normalised values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Edit {
    /// `beginEdit`.
    Begin(ParamID),
    /// `performEdit`.
    Perform(ParamID, ParamValue),
    /// `endEdit`.
    End(ParamID),
}

/// `IComponentHandler`: the controller's edits go on a queue the instance
/// empties on the audio thread; `restartComponent` flags are kept until
/// read.
pub(crate) struct ComponentHandler {
    /// Edits come from the controller's thread, one at a time.
    edits: Mutex<Producer<Edit>>,
    /// Shared with the instance's `Vst3Control`, which hands them to the
    /// session as `PluginRequests`.
    restart: Arc<AtomicI32>,
    dropped: AtomicUsize,
}

impl ComponentHandler {
    /// A handler and the receiving end of its edits.
    pub(crate) fn new(capacity: usize) -> (Self, Consumer<Edit>) {
        let (producer, consumer) = spsc::channel(capacity);
        (
            Self {
                edits: Mutex::new(producer),
                restart: Arc::new(AtomicI32::new(0)),
                dropped: AtomicUsize::new(0),
            },
            consumer,
        )
    }

    fn push(&self, edit: Edit) -> tresult {
        let Ok(mut edits) = self.edits.lock() else {
            return kInternalError;
        };
        if edits.push(edit).is_err() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            return kResultFalse;
        }
        kResultOk
    }

    /// The `RestartFlags` raised since the last call, cleared.
    pub(crate) fn take_restart(&self) -> i32 {
        self.restart.swap(0, Ordering::AcqRel)
    }

    /// The flags themselves, for a handle that reads them elsewhere.
    pub(crate) fn restart_flags(&self) -> Arc<AtomicI32> {
        Arc::clone(&self.restart)
    }

    /// Edits lost to a full queue.
    pub(crate) fn dropped(&self) -> usize {
        self.dropped.load(Ordering::Relaxed)
    }
}

impl Class for ComponentHandler {
    type Interfaces = (IComponentHandler,);
}

impl IComponentHandlerTrait for ComponentHandler {
    unsafe fn beginEdit(&self, id: ParamID) -> tresult {
        self.push(Edit::Begin(id))
    }

    unsafe fn performEdit(&self, id: ParamID, value: ParamValue) -> tresult {
        self.push(Edit::Perform(id, value))
    }

    unsafe fn endEdit(&self, id: ParamID) -> tresult {
        self.push(Edit::End(id))
    }

    unsafe fn restartComponent(&self, flags: int32) -> tresult {
        self.restart.fetch_or(flags, Ordering::AcqRel);
        kResultOk
    }
}

// ---------------------------------------------------------------------------
// State stream
// ---------------------------------------------------------------------------

#[derive(Default)]
struct StreamData {
    bytes: Vec<u8>,
    pos: usize,
}

/// `IBStream` over bytes in memory, for state.
#[derive(Default)]
pub(crate) struct MemoryStream {
    data: Mutex<StreamData>,
}

impl MemoryStream {
    /// A stream to read `bytes` from, at their start.
    pub(crate) fn from_bytes(bytes: &[u8]) -> Self {
        Self {
            data: Mutex::new(StreamData {
                bytes: bytes.to_vec(),
                pos: 0,
            }),
        }
    }

    /// Everything written so far.
    pub(crate) fn bytes(&self) -> Vec<u8> {
        self.data
            .lock()
            .map(|d| d.bytes.clone())
            .unwrap_or_default()
    }
}

impl Class for MemoryStream {
    type Interfaces = (IBStream,);
}

impl IBStreamTrait for MemoryStream {
    unsafe fn read(&self, buffer: *mut c_void, num_bytes: int32, num_read: *mut int32) -> tresult {
        if num_bytes < 0 || (buffer.is_null() && num_bytes > 0) {
            return kInvalidArgument;
        }
        let Ok(mut data) = self.data.lock() else {
            return kInternalError;
        };
        let pos = data.pos.min(data.bytes.len());
        let n = (num_bytes as usize).min(data.bytes.len() - pos);
        // SAFETY: `buffer` has room for `num_bytes` ≥ `n` bytes (the
        // plugin's contract); the source range is inside `bytes`.
        unsafe { ptr::copy_nonoverlapping(data.bytes.as_ptr().add(pos), buffer as *mut u8, n) };
        data.pos = pos + n;
        if !num_read.is_null() {
            // SAFETY: a non-null out-pointer from the plugin.
            unsafe { *num_read = n as int32 };
        }
        kResultOk
    }

    unsafe fn write(
        &self,
        buffer: *mut c_void,
        num_bytes: int32,
        num_written: *mut int32,
    ) -> tresult {
        if num_bytes < 0 || (buffer.is_null() && num_bytes > 0) {
            return kInvalidArgument;
        }
        let Ok(mut data) = self.data.lock() else {
            return kInternalError;
        };
        let n = num_bytes as usize;
        let pos = data.pos;
        if data.bytes.len() < pos + n {
            data.bytes.resize(pos + n, 0);
        }
        // SAFETY: `buffer` holds `n` readable bytes (the plugin's
        // contract); the destination range was just made to fit.
        unsafe {
            ptr::copy_nonoverlapping(buffer as *const u8, data.bytes.as_mut_ptr().add(pos), n)
        };
        data.pos = pos + n;
        if !num_written.is_null() {
            // SAFETY: a non-null out-pointer from the plugin.
            unsafe { *num_written = n as int32 };
        }
        kResultOk
    }

    unsafe fn seek(&self, pos: int64, mode: int32, result: *mut int64) -> tresult {
        let Ok(mut data) = self.data.lock() else {
            return kInternalError;
        };
        let base = match mode {
            m if m == IStreamSeekMode_::kIBSeekSet as int32 => 0,
            m if m == IStreamSeekMode_::kIBSeekCur as int32 => data.pos as i64,
            m if m == IStreamSeekMode_::kIBSeekEnd as int32 => data.bytes.len() as i64,
            _ => return kInvalidArgument,
        };
        let Some(target) = base.checked_add(pos).filter(|t| *t >= 0) else {
            return kInvalidArgument;
        };
        data.pos = target as usize;
        if !result.is_null() {
            // SAFETY: a non-null out-pointer from the plugin.
            unsafe { *result = target };
        }
        kResultOk
    }

    unsafe fn tell(&self, pos: *mut int64) -> tresult {
        if pos.is_null() {
            return kInvalidArgument;
        }
        let Ok(data) = self.data.lock() else {
            return kInternalError;
        };
        // SAFETY: checked non-null above.
        unsafe { *pos = data.pos as int64 };
        kResultOk
    }
}

// ---------------------------------------------------------------------------
// Parameter changes and events (audio thread, preallocated)
// ---------------------------------------------------------------------------

struct QueueData {
    id: ParamID,
    /// In offset order; capacity fixed at creation.
    points: Vec<(i32, f64)>,
}

/// Inserts a point in offset order without allocating; one already at the
/// same offset takes the new value. `None` when the queue is full.
fn insert_point(points: &mut Vec<(i32, f64)>, offset: i32, value: f64) -> Option<usize> {
    let at = points.partition_point(|p| p.0 <= offset);
    if at > 0 && points[at - 1].0 == offset {
        points[at - 1].1 = value;
        return Some(at - 1);
    }
    if points.len() == points.capacity() {
        return None;
    }
    points.insert(at, (offset, value));
    Some(at)
}

/// `IParamValueQueue`: one parameter's points in a block.
pub(crate) struct ParamQueue {
    data: UnsafeCell<QueueData>,
}

// SAFETY: the parameter changes, queues and event lists of an instance are
// only touched by the thread that holds the instance at the time: the host
// fills them before `process` and empties them after, and the plugin reads
// or writes them inside `process` on that same thread. They move between
// threads with the instance and are never used from two at once.
unsafe impl Sync for ParamQueue {}

impl ParamQueue {
    fn new(capacity: usize) -> Self {
        Self {
            data: UnsafeCell::new(QueueData {
                id: 0,
                points: Vec::with_capacity(capacity),
            }),
        }
    }

    /// # Safety
    /// No other reference to the data is live (see the `Sync` note: one
    /// thread, and no call re-enters).
    #[allow(clippy::mut_from_ref)]
    unsafe fn data(&self) -> &mut QueueData {
        // SAFETY: the caller's contract.
        unsafe { &mut *self.data.get() }
    }
}

impl Class for ParamQueue {
    type Interfaces = (IParamValueQueue,);
}

impl IParamValueQueueTrait for ParamQueue {
    unsafe fn getParameterId(&self) -> ParamID {
        // SAFETY: one thread, no other borrow live (see `ParamQueue`).
        unsafe { self.data() }.id
    }

    unsafe fn getPointCount(&self) -> int32 {
        // SAFETY: as above.
        unsafe { self.data() }.points.len() as int32
    }

    unsafe fn getPoint(&self, index: int32, offset: *mut int32, value: *mut ParamValue) -> tresult {
        // SAFETY: as above.
        let data = unsafe { self.data() };
        let Some(&(o, v)) = usize::try_from(index).ok().and_then(|i| data.points.get(i)) else {
            return kInvalidArgument;
        };
        if offset.is_null() || value.is_null() {
            return kInvalidArgument;
        }
        // SAFETY: non-null out-pointers from the plugin.
        unsafe {
            *offset = o;
            *value = v;
        }
        kResultOk
    }

    unsafe fn addPoint(&self, offset: int32, value: ParamValue, index: *mut int32) -> tresult {
        // SAFETY: as above.
        let data = unsafe { self.data() };
        match insert_point(&mut data.points, offset, value) {
            Some(at) => {
                if !index.is_null() {
                    // SAFETY: a non-null out-pointer from the plugin.
                    unsafe { *index = at as int32 };
                }
                kResultOk
            }
            None => kResultFalse,
        }
    }
}

/// `IParameterChanges`: a fixed set of queues, handed out in order.
pub(crate) struct ParamChanges {
    queues: Box<[ComWrapper<ParamQueue>]>,
    used: UnsafeCell<usize>,
}

// SAFETY: see `ParamQueue`.
unsafe impl Sync for ParamChanges {}

impl ParamChanges {
    /// Room for `queues` parameters of `points` points each.
    pub(crate) fn new(queues: usize, points: usize) -> Self {
        Self {
            queues: (0..queues)
                .map(|_| ComWrapper::new(ParamQueue::new(points)))
                .collect(),
            used: UnsafeCell::new(0),
        }
    }

    fn used(&self) -> usize {
        // SAFETY: see `ParamQueue`; a plain read of a `usize`.
        unsafe { *self.used.get() }
    }

    /// The queue of `id`, taking a fresh one if it has none yet.
    fn queue_for(&self, id: ParamID) -> Option<(usize, &ComWrapper<ParamQueue>)> {
        let used = self.used();
        for (i, queue) in self.queues[..used].iter().enumerate() {
            // SAFETY: see `ParamQueue`.
            if unsafe { queue.data() }.id == id {
                return Some((i, queue));
            }
        }
        let queue = self.queues.get(used)?;
        // SAFETY: see `ParamQueue`.
        let data = unsafe { queue.data() };
        data.id = id;
        data.points.clear();
        // SAFETY: as above.
        unsafe { *self.used.get() = used + 1 };
        Some((used, queue))
    }

    /// Queues `value` (normalised) for `id` at `offset`. `false` when the
    /// parameters or the points run out. Never allocates.
    pub(crate) fn add(&self, id: ParamID, offset: i32, value: f64) -> bool {
        let Some((_, queue)) = self.queue_for(id) else {
            return false;
        };
        // SAFETY: see `ParamQueue`.
        insert_point(&mut unsafe { queue.data() }.points, offset, value).is_some()
    }

    /// Moves every point past `last` onto `last`.
    pub(crate) fn clamp_offsets(&self, last: i32) {
        for queue in &self.queues[..self.used()] {
            // SAFETY: see `ParamQueue`.
            for point in &mut unsafe { queue.data() }.points {
                point.0 = point.0.clamp(0, last);
            }
        }
    }

    /// Calls `f` with each parameter's id and its last value.
    pub(crate) fn for_each_last(&self, mut f: impl FnMut(ParamID, f64)) {
        for queue in &self.queues[..self.used()] {
            // SAFETY: see `ParamQueue`.
            let data = unsafe { queue.data() };
            if let Some(&(_, value)) = data.points.last() {
                f(data.id, value);
            }
        }
    }

    /// `true` if nothing is queued.
    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.used() == 0
    }

    /// Empties every queue.
    pub(crate) fn clear(&self) {
        for queue in &self.queues[..self.used()] {
            // SAFETY: see `ParamQueue`.
            unsafe { queue.data() }.points.clear();
        }
        // SAFETY: as above.
        unsafe { *self.used.get() = 0 };
    }
}

impl Class for ParamChanges {
    type Interfaces = (IParameterChanges,);
}

impl IParameterChangesTrait for ParamChanges {
    unsafe fn getParameterCount(&self) -> int32 {
        self.used() as int32
    }

    unsafe fn getParameterData(&self, index: int32) -> *mut IParamValueQueue {
        // Borrowed, as VST3 hosts hand queues out: no new reference.
        usize::try_from(index)
            .ok()
            .filter(|&i| i < self.used())
            .and_then(|i| self.queues[i].as_com_ref::<IParamValueQueue>())
            .map_or(ptr::null_mut(), |r| r.as_ptr())
    }

    unsafe fn addParameterData(
        &self,
        id: *const ParamID,
        index: *mut int32,
    ) -> *mut IParamValueQueue {
        if id.is_null() {
            return ptr::null_mut();
        }
        // SAFETY: a non-null id pointer from the plugin.
        let id = unsafe { *id };
        let Some((at, queue)) = self.queue_for(id) else {
            return ptr::null_mut();
        };
        if !index.is_null() {
            // SAFETY: a non-null out-pointer from the plugin.
            unsafe { *index = at as int32 };
        }
        queue
            .as_com_ref::<IParamValueQueue>()
            .map_or(ptr::null_mut(), |r| r.as_ptr())
    }
}

/// `IEventList` with a fixed capacity.
pub(crate) struct EventList {
    events: UnsafeCell<Vec<Event>>,
}

// SAFETY: see `ParamQueue`.
unsafe impl Sync for EventList {}

impl EventList {
    /// Room for `capacity` events.
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            events: UnsafeCell::new(Vec::with_capacity(capacity)),
        }
    }

    #[allow(clippy::mut_from_ref)]
    fn events(&self) -> &mut Vec<Event> {
        // SAFETY: see `ParamQueue`: one thread, and no reference handed
        // out outlives the call that made it.
        unsafe { &mut *self.events.get() }
    }

    /// Adds an event; `false` when full. Never allocates.
    pub(crate) fn push(&self, event: Event) -> bool {
        let events = self.events();
        if events.len() == events.capacity() {
            return false;
        }
        events.push(event);
        true
    }

    /// Moves every event past `last` onto `last`.
    pub(crate) fn clamp_offsets(&self, last: i32) {
        for event in self.events() {
            event.sampleOffset = event.sampleOffset.clamp(0, last);
        }
    }

    /// Empties the list.
    pub(crate) fn clear(&self) {
        self.events().clear();
    }
}

impl Class for EventList {
    type Interfaces = (IEventList,);
}

impl IEventListTrait for EventList {
    unsafe fn getEventCount(&self) -> int32 {
        self.events().len() as int32
    }

    unsafe fn getEvent(&self, index: int32, e: *mut Event) -> tresult {
        let Some(event) = usize::try_from(index)
            .ok()
            .and_then(|i| self.events().get(i))
        else {
            return kInvalidArgument;
        };
        if e.is_null() {
            return kInvalidArgument;
        }
        // SAFETY: a non-null out-pointer from the plugin.
        unsafe { *e = *event };
        kResultOk
    }

    unsafe fn addEvent(&self, e: *mut Event) -> tresult {
        if e.is_null() {
            return kInvalidArgument;
        }
        // SAFETY: a non-null event from the plugin.
        if self.push(unsafe { *e }) {
            kResultOk
        } else {
            kResultFalse
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vst3::ComRef;
    use vst3::Steinberg::Vst::IComponentHandler;

    #[test]
    fn the_stream_reads_writes_and_seeks() {
        let stream = ComWrapper::new(MemoryStream::default());
        let s = stream.as_com_ref::<IBStream>().unwrap();
        let mut bytes = *b"hello";
        let mut n = 0;
        // SAFETY: live stream; buffers outlive the calls.
        unsafe {
            assert_eq!(
                s.write(bytes.as_mut_ptr() as *mut c_void, 5, &mut n),
                kResultOk
            );
            assert_eq!(n, 5);
            let mut at = -1;
            assert_eq!(s.tell(&mut at), kResultOk);
            assert_eq!(at, 5);
            assert_eq!(
                s.seek(1, IStreamSeekMode_::kIBSeekSet as int32, &mut at),
                kResultOk
            );
            let mut two = [0u8; 2];
            assert_eq!(
                s.read(two.as_mut_ptr() as *mut c_void, 2, &mut n),
                kResultOk
            );
            assert_eq!((&two, n), (b"el", 2));
            assert_eq!(
                s.seek(-1, IStreamSeekMode_::kIBSeekEnd as int32, &mut at),
                kResultOk
            );
            assert_eq!(at, 4);
            let mut rest = [0u8; 8];
            assert_eq!(
                s.read(rest.as_mut_ptr() as *mut c_void, 8, &mut n),
                kResultOk
            );
            assert_eq!((rest[0], n), (b'o', 1));
            assert_eq!(
                s.seek(-9, IStreamSeekMode_::kIBSeekCur as int32, &mut at),
                kInvalidArgument
            );
        }
        assert_eq!(stream.bytes(), b"hello");
        let reader = ComWrapper::new(MemoryStream::from_bytes(b"abc"));
        let r = reader.as_com_ref::<IBStream>().unwrap();
        let mut out = [0u8; 3];
        let mut n = 0;
        // SAFETY: as above.
        unsafe { r.read(out.as_mut_ptr() as *mut c_void, 3, &mut n) };
        assert_eq!(&out, b"abc");
    }

    #[test]
    fn parameter_points_stay_in_offset_order_without_growing() {
        let changes = ComWrapper::new(ParamChanges::new(2, 3));
        assert!(changes.is_empty());
        assert!(changes.add(7, 40, 0.4));
        assert!(changes.add(7, 10, 0.1));
        assert!(changes.add(7, 10, 0.15), "same offset: replaced");
        assert!(changes.add(7, 90, 0.9));
        assert!(!changes.add(7, 50, 0.5), "three points is the room");
        assert!(changes.add(8, 0, 1.0));
        assert!(!changes.add(9, 0, 1.0), "two parameters is the room");
        changes.clamp_offsets(63);
        let c = changes.as_com_ref::<IParameterChanges>().unwrap();
        // SAFETY: live objects; out-pointers on the stack.
        unsafe {
            assert_eq!(c.getParameterCount(), 2);
            let q = ComRef::from_raw(c.getParameterData(0)).unwrap();
            assert_eq!(q.getParameterId(), 7);
            let mut got = Vec::new();
            for i in 0..q.getPointCount() {
                let (mut o, mut v) = (0, 0.0);
                assert_eq!(q.getPoint(i, &mut o, &mut v), kResultOk);
                got.push((o, v));
            }
            assert_eq!(got, [(10, 0.15), (40, 0.4), (63, 0.9)]);
            assert!(c.getParameterData(2).is_null());
            // The plugin's side: an output queue for a new id.
            let mut index = -1;
            let id: ParamID = 8;
            let q8 = ComRef::from_raw(c.addParameterData(&id, &mut index)).unwrap();
            assert_eq!(index, 1);
            let mut at = -1;
            assert_eq!(q8.addPoint(5, 0.25, &mut at), kResultOk);
            assert_eq!(at, 1);
        }
        let mut last = Vec::new();
        changes.for_each_last(|id, v| last.push((id, v)));
        assert_eq!(last, [(7, 0.9), (8, 0.25)]);
        changes.clear();
        assert!(changes.is_empty());
    }

    #[test]
    fn controller_edits_and_restart_flags_reach_the_host() {
        let (handler, mut edits) = ComponentHandler::new(2);
        let handler = ComWrapper::new(handler);
        let h = handler.as_com_ref::<IComponentHandler>().unwrap();
        // SAFETY: a live handler.
        unsafe {
            assert_eq!(h.beginEdit(3), kResultOk);
            assert_eq!(h.performEdit(3, 0.75), kResultOk);
            assert_eq!(h.endEdit(3), kResultFalse, "queue full");
            assert_eq!(h.restartComponent(8), kResultOk);
            assert_eq!(h.restartComponent(2), kResultOk);
        }
        assert_eq!(edits.pop(), Some(Edit::Begin(3)));
        assert_eq!(edits.pop(), Some(Edit::Perform(3, 0.75)));
        assert_eq!(edits.pop(), None);
        assert_eq!(handler.dropped(), 1);
        assert_eq!(handler.take_restart(), 10);
        assert_eq!(handler.take_restart(), 0);
    }

    #[test]
    fn messages_and_attributes_are_made_for_the_plugin() {
        let host = ComWrapper::new(HostApp);
        let app = host.as_com_ref::<IHostApplication>().unwrap();
        let mut name = [0u16; 128];
        let mut cid = IMessage::IID.map(|b| b as std::ffi::c_char);
        let mut iid = cid;
        let mut obj = ptr::null_mut();
        // SAFETY: live objects; every pointer is to stack data that
        // outlives the calls.
        unsafe {
            assert_eq!(app.getName(&mut name), kResultOk);
            assert_eq!(app.createInstance(&mut cid, &mut iid, &mut obj), kResultOk);
            let message = vst3::ComPtr::from_raw(obj as *mut IMessage).unwrap();
            message.setMessageID(c"ping".as_ptr());
            assert_eq!(
                CStr::from_ptr(message.getMessageID()).to_str().unwrap(),
                "ping"
            );
            let attrs = ComRef::from_raw(message.getAttributes()).unwrap();
            assert_eq!(attrs.setInt(c"n".as_ptr(), 42), kResultOk);
            let mut n = 0;
            assert_eq!(attrs.getInt(c"n".as_ptr(), &mut n), kResultOk);
            assert_eq!(n, 42);
            let mut f = 0.0;
            assert_eq!(attrs.getFloat(c"n".as_ptr(), &mut f), kResultFalse);
            let text: Vec<u16> = "hi\0".encode_utf16().collect();
            assert_eq!(attrs.setString(c"s".as_ptr(), text.as_ptr()), kResultOk);
            let mut back = [0u16; 8];
            assert_eq!(
                attrs.getString(c"s".as_ptr(), back.as_mut_ptr(), 16),
                kResultOk
            );
            assert_eq!(&back[..3], &text[..]);
            let blob = [1u8, 2, 3];
            assert_eq!(
                attrs.setBinary(c"b".as_ptr(), blob.as_ptr() as *const c_void, 3),
                kResultOk
            );
            let (mut p, mut len) = (ptr::null(), 0);
            assert_eq!(attrs.getBinary(c"b".as_ptr(), &mut p, &mut len), kResultOk);
            assert_eq!(
                std::slice::from_raw_parts(p as *const u8, len as usize),
                &blob
            );
            let mut other = [0 as std::ffi::c_char; 16];
            assert_eq!(
                app.createInstance(&mut other, &mut iid, &mut obj),
                kResultFalse
            );
            assert!(obj.is_null());
        }
        assert_eq!(super::super::module::utf16_to_string(&name), HOST_NAME);
    }
}
