// SPDX-License-Identifier: GPL-3.0-or-later
// Opening a camera is from Mcaster1DSPEncoder2, commit 23ed614.
//! Cameras and video files through AVFoundation. An iPhone near the Mac is a camera like any other.

use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchRetained};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyObject, Bool, ProtocolObject};
use objc2::{AnyThread, DefinedClass, define_class, msg_send};
use objc2_av_foundation::{
    AVAssetWriter, AVAssetWriterInput, AVAssetWriterStatus, AVAuthorizationStatus, AVCaptureConnection, AVCaptureDevice,
    AVCaptureDeviceInput, AVCaptureOutput, AVCaptureSession, AVCaptureSessionPreset1280x720, AVCaptureSessionPreset1920x1080,
    AVCaptureSessionPresetHigh, AVCaptureVideoDataOutput, AVCaptureVideoDataOutputSampleBufferDelegate, AVFileTypeQuickTimeMovie,
    AVMediaTypeVideo, AVVideoAverageBitRateKey, AVVideoCodecKey, AVVideoCodecTypeH264, AVVideoCompressionPropertiesKey,
    AVVideoHeightKey, AVVideoMaxKeyFrameIntervalDurationKey, AVVideoWidthKey,
};
use objc2_core_media::{CMClock, CMSampleBuffer, CMSyncConvertTime, CMTime, CMTimeFlags};
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetBaseAddressOfPlane, CVPixelBufferGetBytesPerRowOfPlane, CVPixelBufferGetHeight,
    CVPixelBufferGetHeightOfPlane, CVPixelBufferGetPixelFormatType, CVPixelBufferGetPlaneCount, CVPixelBufferGetWidth,
    CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
    kCVPixelFormatType_420YpCbCr8BiPlanarFullRange, kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
};
use objc2_foundation::{NSDictionary, NSError, NSNumber, NSObject, NSObjectProtocol, NSString, NSURL};

use crate::{Clip, Device, Picture, Shared, State, small};

pub const WORKS: bool = true;

/// How long the user may think about the question whether we may.
const ANSWER: Duration = Duration::from_secs(120);
/// A camera without a picture for this long has a problem.
const STALLED: Duration = Duration::from_secs(5);
/// Bits for each picture element and second, which is 12 Mbit/s at 1080p.
const BITS: f64 = 12_000_000.0 / (1920.0 * 1080.0);

pub fn cameras() -> Vec<Device> {
    autoreleasepool(|_| {
        // SAFETY: A constant of the system. The newer way to ask needs macOS 14 for cameras on a cable.
        #[allow(deprecated)]
        let found = unsafe {
            let Some(video) = AVMediaTypeVideo else { return Vec::new() };
            AVCaptureDevice::devicesWithMediaType(video)
        };
        let device = |device: Retained<AVCaptureDevice>| {
            // SAFETY: Plain getters.
            let (id, name) = unsafe { (device.uniqueID(), device.localizedName()) };
            Device { id: id.to_string(), name: name.to_string() }
        };
        found.iter().map(device).collect()
    })
}

fn time(seconds: i64) -> CMTime {
    CMTime { value: seconds, timescale: 1, flags: CMTimeFlags::Valid, epoch: 0 }
}

pub fn seconds(time: CMTime) -> Option<f64> {
    (time.flags.contains(CMTimeFlags::Valid) && time.timescale > 0).then(|| time.value as f64 / f64::from(time.timescale))
}

/// With the number of the system and what lies below it, because the words alone often say nothing.
pub fn words(error: Option<Retained<NSError>>) -> String {
    let Some(error) = error else { return "the system doesn't say why".into() };
    let mut words = format!("{} ({} {})", error.localizedDescription(), error.domain(), error.code());
    if let Some(reason) = error.localizedFailureReason() {
        words = format!("{words}: {reason}");
    }
    for below in error.underlyingErrors().iter() {
        words = format!("{words}, {} {}", below.domain(), below.code());
    }
    words
}

/// A file being written. Used under the lock of [`Shared`].
pub struct Writer {
    writer: Retained<AVAssetWriter>,
    /// Made with the first picture, which tells the size.
    input: Option<Retained<AVAssetWriterInput>>,
    first: f64,
    last: f64,
    started: Option<Instant>,
    frames: u64,
    lost: u64,
    /// Pictures from before the last one.
    back: u64,
}

// SAFETY: A writer may be used from any thread, one at a time, and the lock around it sees to that.
unsafe impl Send for Writer {}

impl Writer {
    fn new(path: &Path) -> Result<Self, String> {
        let url = NSURL::from_file_path(path).ok_or("this is no file name")?;
        // SAFETY: Constants of the system, and settings made before writing begins.
        let writer = unsafe {
            let kind = AVFileTypeQuickTimeMovie.ok_or("the system writes no video files")?;
            let writer = AVAssetWriter::assetWriterWithURL_fileType_error(&url, kind).map_err(|e| words(Some(e)))?;
            writer.setMovieFragmentInterval(time(1));
            writer
        };
        Ok(Self { writer, input: None, first: 0.0, last: 0.0, started: None, frames: 0, lost: 0, back: 0 })
    }

    fn begin(&mut self, (width, height): (usize, usize), at: CMTime) -> Result<(), String> {
        let bits = NSNumber::new_f64((width * height) as f64 * BITS);
        let apart = NSNumber::new_f64(1.0);
        let (w, h) = (NSNumber::new_usize(width), NSNumber::new_usize(height));
        // SAFETY: The keys are constants of the system and have values of the kinds they ask for. An input is only
        // added if the writer takes it, and before writing begins.
        unsafe {
            let none = "the system has no H.264";
            let inner_keys = [AVVideoAverageBitRateKey.ok_or(none)?, AVVideoMaxKeyFrameIntervalDurationKey.ok_or(none)?];
            let inner: [&AnyObject; 2] = [&bits, &apart];
            let inner = NSDictionary::from_slices(&inner_keys, &inner);
            let keys = [
                AVVideoCodecKey.ok_or(none)?,
                AVVideoWidthKey.ok_or(none)?,
                AVVideoHeightKey.ok_or(none)?,
                AVVideoCompressionPropertiesKey.ok_or(none)?,
            ];
            let values: [&AnyObject; 4] = [AVVideoCodecTypeH264.ok_or(none)?, &w, &h, &inner];
            let settings = NSDictionary::from_slices(&keys, &values);
            let video = AVMediaTypeVideo.ok_or(none)?;
            let input = AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings(video, Some(&settings));
            input.setExpectsMediaDataInRealTime(true);
            if !self.writer.canAddInput(&input) {
                return Err("the system can't compress this picture".into());
            }
            self.writer.addInput(&input);
            if !self.writer.startWriting() {
                return Err(words(self.writer.error()));
            }
            self.writer.startSessionAtSourceTime(at);
            self.input = Some(input);
        }
        Ok(())
    }

    /// `taken` is the moment of this picture on the clock of the computer.
    fn add(&mut self, sample: &CMSampleBuffer, size: (usize, usize), at: CMTime, taken: Instant) -> Result<(), String> {
        let Some(now) = seconds(at) else { return Ok(()) };
        if self.input.is_none() {
            self.begin(size, at)?;
            (self.first, self.last, self.started) = (now, now, Some(taken));
        }
        let Some(input) = &self.input else { return Ok(()) };
        // One that isn't later than the last would spoil the whole file.
        if self.frames > 0 && now <= self.last {
            self.back += 1;
            return Ok(());
        }
        // SAFETY: Writing has begun, and only when the input says that it is ready.
        unsafe {
            if !input.isReadyForMoreMediaData() {
                self.lost += 1;
            } else if input.appendSampleBuffer(sample) {
                self.frames += 1;
                self.last = now;
            } else {
                let (n, step) = (self.frames, now - self.last);
                return Err(format!("{}, at picture {n}, {step:.4} s after the last", words(self.writer.error())));
            }
        }
        Ok(())
    }

    /// Doesn't wait: the answer comes into `shared`.
    fn finish(self, shared: &Arc<Shared>) {
        let (Some(input), Some(started)) = (&self.input, self.started) else {
            shared.lock().finished = Some(Err("the camera sent no picture".into()));
            return;
        };
        let clip = Clip { started, seconds: self.last - self.first, frames: self.frames, lost: self.lost + self.back };
        let (shared, writer) = (shared.clone(), self.writer.clone());
        let done = RcBlock::new(move || {
            // SAFETY: Plain getters, after writing has ended.
            let (status, error) = unsafe { (writer.status(), writer.error()) };
            let good = status == AVAssetWriterStatus::Completed;
            shared.lock().finished = Some(if good { Ok(clip.clone()) } else { Err(words(error)) });
        });
        // SAFETY: Writing has begun, and nothing is added any more. The block may be called from any thread.
        unsafe {
            input.markAsFinished();
            self.writer.finishWritingWithCompletionHandler(&done);
        }
    }
}

/// Reads the two planes of a picture.
pub fn preview(image: &CVPixelBuffer) -> Option<Picture> {
    let kind = CVPixelBufferGetPixelFormatType(image);
    let full = kind == kCVPixelFormatType_420YpCbCr8BiPlanarFullRange;
    if !full && kind != kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange || CVPixelBufferGetPlaneCount(image) != 2 {
        return None;
    }
    let flags = CVPixelBufferLockFlags::ReadOnly;
    // SAFETY: Unlocked at the end, with the same flags.
    if unsafe { CVPixelBufferLockBaseAddress(image, flags) } != 0 {
        return None;
    }
    let plane = |i| {
        let start = CVPixelBufferGetBaseAddressOfPlane(image, i).cast::<u8>().cast_const();
        let (row, rows) = (CVPixelBufferGetBytesPerRowOfPlane(image, i), CVPixelBufferGetHeightOfPlane(image, i));
        // SAFETY: The buffer is locked until after the last use, and the plane has so many rows of so many bytes.
        (!start.is_null()).then(|| (unsafe { std::slice::from_raw_parts(start, row * rows) }, row))
    };
    let size = (CVPixelBufferGetWidth(image), CVPixelBufferGetHeight(image));
    let picture = plane(0).zip(plane(1)).and_then(|(luma, chroma)| small(luma, chroma, size, full));
    // SAFETY: It was locked above.
    unsafe { CVPixelBufferUnlockBaseAddress(image, flags) };
    picture
}

/// What the receiver needs from outside.
struct Ears {
    shared: Arc<Shared>,
    /// Times of pictures are on the clock of their session.
    session: Retained<AVCaptureSession>,
}

/// The moment of a picture, on the clock that sound uses too.
fn moment(session: &AVCaptureSession, at: CMTime) -> Option<Instant> {
    // SAFETY: Plain getters, and clocks of the system that live as long as we hold them.
    unsafe {
        let host = CMClock::host_time_clock();
        let at = match session.synchronizationClock() {
            Some(clock) => CMSyncConvertTime(at, &clock, &host),
            None => at,
        };
        let (now, instant) = (seconds(host.time())?, Instant::now());
        let ago = now - seconds(at)?;
        // Slightly in the future happens; anything far off is a clock we don't know.
        match ago {
            a if (0.0..10.0).contains(&a) => instant.checked_sub(Duration::from_secs_f64(a)),
            a if (-1.0..0.0).contains(&a) => Some(instant + Duration::from_secs_f64(-a)),
            _ => None,
        }
    }
}

fn receive(ears: &Ears, sample: &CMSampleBuffer) {
    // SAFETY: Plain getters.
    let (image, at) = unsafe { (sample.image_buffer(), sample.presentation_time_stamp()) };
    let Some(image) = image else { return };
    let size = (CVPixelBufferGetWidth(&image), CVPixelBufferGetHeight(&image));
    let taken = moment(&ears.session, at).unwrap_or_else(Instant::now);
    let mut guard = ears.shared.lock();
    let state: &mut State = &mut guard;
    (state.size, state.since) = (size, Some(Instant::now()));
    if let Some(writer) = &mut state.writer {
        match writer.add(sample, size, at, taken) {
            Ok(()) => state.started = writer.started,
            Err(e) => {
                state.writer = None;
                state.finished = Some(Err(e));
            }
        }
    }
    drop(guard);
    if let Some(mut picture) = preview(&image) {
        let mut state = ears.shared.lock();
        picture.number = state.newest.as_ref().map_or(1, |p| p.number + 1);
        state.newest = Some(Arc::new(picture));
    }
}

define_class!(
    // SAFETY: `NSObject` may be subclassed, and there is no `Drop`.
    #[unsafe(super(NSObject))]
    #[ivars = Ears]
    struct Receiver;

    // SAFETY: There is nothing to keep to.
    unsafe impl NSObjectProtocol for Receiver {}

    // SAFETY: The signature is that of the protocol.
    unsafe impl AVCaptureVideoDataOutputSampleBufferDelegate for Receiver {
        #[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
        fn camera(&self, _: &AVCaptureOutput, sample: &CMSampleBuffer, _: &AVCaptureConnection) {
            receive(self.ivars(), sample);
        }
    }
);

impl Receiver {
    fn new(ears: Ears) -> Retained<Self> {
        let new = Self::alloc().set_ivars(ears);
        // SAFETY: `init` of `NSObject` has this signature.
        unsafe { msg_send![super(new), init] }
    }
}

pub struct Running {
    session: Retained<AVCaptureSession>,
    device: Retained<AVCaptureDevice>,
    output: Retained<AVCaptureVideoDataOutput>,
    shared: Arc<Shared>,
    start: Instant,
    /// The system does not keep it.
    _receiver: Retained<Receiver>,
}

// SAFETY: Sessions, devices and outputs may be used from any thread, and here only one does at a time. The receiver has
// only `Shared`, which has a lock, and the session, of which it asks nothing but the clock.
unsafe impl Send for Running {}

fn may_use_cameras() -> Result<(), String> {
    const NO: &str = "macOS does not allow it: System Settings, Privacy & Security, Camera";
    // SAFETY: A constant of the system.
    let video = unsafe { AVMediaTypeVideo }.ok_or("there is no video")?;
    // SAFETY: A plain question.
    let status = unsafe { AVCaptureDevice::authorizationStatusForMediaType(video) };
    if status == AVAuthorizationStatus::Authorized {
        return Ok(());
    }
    if status != AVAuthorizationStatus::NotDetermined {
        return Err(NO.into());
    }
    let (say, answer) = channel();
    let block = RcBlock::new(move |yes: Bool| {
        let _ = say.send(yes.as_bool());
    });
    // SAFETY: The block may be called from any thread.
    unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(video, &block) };
    match answer.recv_timeout(ANSWER) {
        Ok(true) => Ok(()),
        _ => Err(NO.into()),
    }
}

impl Running {
    pub fn start(id: &str, shared: &Arc<Shared>) -> Result<Self, String> {
        may_use_cameras()?;
        autoreleasepool(|_| Self::open(id, shared))
    }

    fn open(id: &str, shared: &Arc<Shared>) -> Result<Self, String> {
        // SAFETY: Everything is used as its documentation asks, by one thread. An input or output is only added if the
        // session takes it.
        unsafe {
            let device = AVCaptureDevice::deviceWithUniqueID(&NSString::from_str(id)).ok_or("the camera is not connected")?;
            let input = AVCaptureDeviceInput::deviceInputWithDevice_error(&device).map_err(|e| words(Some(e)))?;
            let session = AVCaptureSession::new();
            if !session.canAddInput(&input) {
                return Err("the camera can't be used".into());
            }
            session.addInput(&input);
            for preset in [AVCaptureSessionPreset1920x1080, AVCaptureSessionPreset1280x720, AVCaptureSessionPresetHigh] {
                if session.canSetSessionPreset(preset) {
                    session.setSessionPreset(preset);
                    break;
                }
            }
            let output = AVCaptureVideoDataOutput::new();
            // What the chip compresses without turning it into something else first.
            let format = NSNumber::new_u32(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange);
            let format: &AnyObject = &format;
            // The value of `kCVPixelBufferPixelFormatTypeKey`.
            let key = NSString::from_str("PixelFormatType");
            output.setVideoSettings(Some(&NSDictionary::from_slices(&[&*key], &[format])));
            output.setAlwaysDiscardsLateVideoFrames(false);
            let receiver = Receiver::new(Ears { shared: shared.clone(), session: session.clone() });
            let queue: DispatchRetained<DispatchQueue> = DispatchQueue::new("com.mcaster1.podbooth.camera", None);
            output.setSampleBufferDelegate_queue(Some(ProtocolObject::from_ref(&*receiver)), Some(&queue));
            if !session.canAddOutput(&output) {
                return Err("the camera can't be used".into());
            }
            session.addOutput(&output);
            session.startRunning();
            if !session.isRunning() {
                return Err("the camera doesn't start".into());
            }
            Ok(Self { session, device, output, shared: shared.clone(), start: Instant::now(), _receiver: receiver })
        }
    }

    pub fn record(&self, path: &Path) -> Result<(), String> {
        let writer = autoreleasepool(|_| Writer::new(path))?;
        let mut state = self.shared.lock();
        if state.writer.is_some() {
            return Err("this camera is already recording".into());
        }
        (state.writer, state.started, state.finished) = (Some(writer), None, None);
        Ok(())
    }

    pub fn stop(&self) {
        let writer = self.shared.lock().writer.take();
        if let Some(writer) = writer {
            autoreleasepool(|_| writer.finish(&self.shared));
        }
    }

    pub fn problem(&self) -> Option<String> {
        // SAFETY: Plain getters.
        let (connected, running) = unsafe { (self.device.isConnected(), self.session.isRunning()) };
        let since = self.shared.lock().since.unwrap_or(self.start);
        match () {
            () if !connected => Some("the camera is not connected".into()),
            () if !running => Some("the camera went off".into()),
            () if since.elapsed() > STALLED => Some("the camera gives no picture".into()),
            () => None,
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let recording = self.shared.lock().writer.is_some();
        self.stop();
        // SAFETY: Both may be done at any time. Without a receiver no picture comes any more.
        unsafe {
            self.output.setSampleBufferDelegate_queue(None, None);
            self.session.stopRunning();
        }
        let begun = Instant::now();
        while recording && self.shared.lock().finished.is_none() && begun.elapsed() < Duration::from_secs(4) {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
