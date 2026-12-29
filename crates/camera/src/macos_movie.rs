// SPDX-License-Identifier: GPL-3.0-or-later
//! Writes the finished video: H.264 and AAC in an MP4, compressed by the chip of the computer.

use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use block2::RcBlock;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2_av_foundation::{
    AVAssetReader, AVAssetReaderOutput, AVAssetReaderStatus, AVAssetReaderTrackOutput, AVAssetWriter, AVAssetWriterInput,
    AVAssetWriterInputPixelBufferAdaptor, AVAssetWriterStatus, AVFileTypeMPEG4, AVMediaTypeAudio, AVMediaTypeVideo, AVURLAsset,
    AVVideoAverageBitRateKey, AVVideoCodecKey, AVVideoCodecTypeH264, AVVideoColorPrimaries_ITU_R_709_2, AVVideoColorPrimariesKey,
    AVVideoColorPropertiesKey, AVVideoCompressionPropertiesKey, AVVideoHeightKey, AVVideoMaxKeyFrameIntervalDurationKey,
    AVVideoScalingModeKey, AVVideoScalingModeResizeAspect, AVVideoTransferFunction_ITU_R_709_2, AVVideoTransferFunctionKey,
    AVVideoWidthKey, AVVideoYCbCrMatrix_ITU_R_709_2, AVVideoYCbCrMatrixKey,
};
use objc2_core_foundation::CFRetained;
use objc2_core_media::{CMSampleBuffer, CMTime, CMTimeFlags};
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferCreate, CVPixelBufferGetBaseAddressOfPlane, CVPixelBufferGetBytesPerRowOfPlane,
    CVPixelBufferGetHeight, CVPixelBufferGetHeightOfPlane, CVPixelBufferGetPlaneCount, CVPixelBufferGetWidth,
    CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
    kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};

use crate::compose::{Canvas, Plane, cells};
use crate::file::{File, Pictures};
use crate::system::{seconds, words};
use crate::{FPS, HEIGHT, Movie, WIDTH, planes};

/// Bits for each second of the picture.
const BITS: u32 = 12_000_000;
const SOUND_BITS: u32 = 192_000;
/// `aac ` and `lpcm` as the system writes them.
const AAC: u32 = u32::from_be_bytes(*b"aac ");
const PCM: u32 = u32::from_be_bytes(*b"lpcm");
/// Something hangs if the system takes nothing for this long.
const STALLED: Duration = Duration::from_secs(30);

type Settings = Retained<NSDictionary<NSString, AnyObject>>;

fn numbers(list: &[(&str, u32)]) -> Settings {
    let names: Vec<_> = list.iter().map(|(n, _)| NSString::from_str(n)).collect();
    let names: Vec<&NSString> = names.iter().map(|n| &**n).collect();
    let values: Vec<Retained<AnyObject>> = list.iter().map(|(_, v)| NSNumber::new_u32(*v).into()).collect();
    NSDictionary::from_retained_objects(&names, &values)
}

fn picture_settings() -> Option<Settings> {
    let (w, h) = (NSNumber::new_usize(WIDTH), NSNumber::new_usize(HEIGHT));
    let (bits, apart) = (NSNumber::new_u32(BITS), NSNumber::new_f64(2.0));
    // SAFETY: Constants of the system, each with a value of the kind it asks for.
    unsafe {
        let inner: [&AnyObject; 2] = [&bits, &apart];
        let inner = NSDictionary::from_slices(&[AVVideoAverageBitRateKey?, AVVideoMaxKeyFrameIntervalDurationKey?], &inner);
        let colors: [&AnyObject; 3] =
            [AVVideoColorPrimaries_ITU_R_709_2?, AVVideoTransferFunction_ITU_R_709_2?, AVVideoYCbCrMatrix_ITU_R_709_2?];
        let names = [AVVideoColorPrimariesKey?, AVVideoTransferFunctionKey?, AVVideoYCbCrMatrixKey?];
        let colors = NSDictionary::from_slices(&names, &colors);
        let keys = [
            AVVideoCodecKey?,
            AVVideoWidthKey?,
            AVVideoHeightKey?,
            // Pictures of another shape get black borders.
            AVVideoScalingModeKey?,
            AVVideoCompressionPropertiesKey?,
            AVVideoColorPropertiesKey?,
        ];
        let values: [&AnyObject; 6] = [AVVideoCodecTypeH264?, &w, &h, AVVideoScalingModeResizeAspect?, &inner, &colors];
        Some(NSDictionary::from_slices(&keys, &values))
    }
}

/// Makes a buffer of the system out of planes of our own.
fn buffer((luma, chroma): (&[u8], &[u8]), (width, height): (usize, usize)) -> Option<CFRetained<CVPixelBuffer>> {
    let mut made: *mut CVPixelBuffer = std::ptr::null_mut();
    let kind = kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange;
    // SAFETY: Writes a new buffer to `made`, which we own then.
    let buffer = unsafe {
        CVPixelBufferCreate(None, width, height, kind, None, NonNull::from(&mut made));
        CFRetained::from_raw(NonNull::new(made)?)
    };
    let flags = CVPixelBufferLockFlags(0);
    // SAFETY: Unlocked at the end, with the same flags.
    if unsafe { CVPixelBufferLockBaseAddress(&buffer, flags) } != 0 {
        return None;
    }
    for (i, (plane, rows)) in [(luma, height), (chroma, height / 2)].into_iter().enumerate() {
        let start = CVPixelBufferGetBaseAddressOfPlane(&buffer, i).cast::<u8>();
        let step = CVPixelBufferGetBytesPerRowOfPlane(&buffer, i);
        if start.is_null() || step < width {
            continue;
        }
        for (y, row) in plane.chunks_exact(width).take(rows).enumerate() {
            // SAFETY: The buffer is locked, and the plane has `rows` rows of `step` bytes, which is not less than a row.
            unsafe { std::ptr::copy_nonoverlapping(row.as_ptr(), start.add(y * step), width) };
        }
    }
    // SAFETY: It was locked above.
    unsafe { CVPixelBufferUnlockBaseAddress(&buffer, flags) };
    Some(buffer)
}

/// The sound of a file, as the writer wants it.
struct Sound {
    reader: Retained<AVAssetReader>,
    output: Retained<AVAssetReaderOutput>,
}

impl Sound {
    fn open(path: &Path) -> Result<Self, String> {
        let url = NSURL::from_file_path(path).ok_or("this is no file name")?;
        let wanted = numbers(&[
            ("AVFormatIDKey", PCM),
            ("AVLinearPCMBitDepthKey", 32),
            ("AVLinearPCMIsFloatKey", 1),
            ("AVLinearPCMIsBigEndianKey", 0),
            ("AVLinearPCMIsNonInterleaved", 0),
        ]);
        // SAFETY: The address is that of a file, and the settings describe plain samples. The output is new, belongs to a
        // track of this asset, and is added before reading starts.
        #[allow(deprecated)]
        unsafe {
            let asset = AVURLAsset::URLAssetWithURL_options(&url, None).into_super();
            let kind = AVMediaTypeAudio.ok_or("there is no sound")?;
            let track = asset.tracksWithMediaType(kind).firstObject().ok_or("the sound can't be read")?;
            let output = AVAssetReaderTrackOutput::assetReaderTrackOutputWithTrack_outputSettings(&track, Some(&wanted));
            let output: Retained<AVAssetReaderOutput> = output.into_super();
            let reader = AVAssetReader::assetReaderWithAsset_error(&asset).map_err(|e| words(Some(e)))?;
            if !reader.canAddOutput(&output) {
                return Err("the sound can't be read".into());
            }
            reader.addOutput(&output);
            if !reader.startReading() {
                return Err(words(reader.error()));
            }
            Ok(Self { reader, output })
        }
    }

    fn next(&self) -> Result<Option<Retained<CMSampleBuffer>>, String> {
        // SAFETY: Reading has started, and only this thread reads.
        let next = unsafe { self.output.copyNextSampleBuffer() };
        // SAFETY: Plain getters.
        let (status, error) = unsafe { (self.reader.status(), self.reader.error()) };
        if next.is_none() && status == AVAssetReaderStatus::Failed {
            return Err(words(error));
        }
        Ok(next)
    }
}

/// Goes through one film, picture by picture.
struct Strip {
    pictures: Pictures,
    /// The one that is seen, and the one after it.
    now: Option<CFRetained<CVPixelBuffer>>,
    next: Option<(f64, CFRetained<CVPixelBuffer>)>,
}

impl Strip {
    /// The picture that is on at this second of the film.
    fn at(&mut self, wanted: f64) -> Result<Option<CFRetained<CVPixelBuffer>>, String> {
        loop {
            if let Some((_, picture)) = self.next.take_if(|(at, _)| *at <= wanted + 0.25 / f64::from(FPS)) {
                self.now = Some(picture);
            }
            if self.next.is_some() {
                break;
            }
            match self.pictures.image()? {
                Some(next) => self.next = Some(next),
                None => break,
            }
        }
        // The first picture of a film may be a little late.
        Ok(self.now.clone().or_else(|| self.next.as_ref().map(|(_, p)| p.clone())))
    }
}

/// Puts a picture of the system into a cell.
fn put(canvas: &mut Canvas, image: &CVPixelBuffer, cell: [usize; 4], whole: bool) {
    let flags = CVPixelBufferLockFlags::ReadOnly;
    // SAFETY: Unlocked at the end, with the same flags.
    if CVPixelBufferGetPlaneCount(image) != 2 || unsafe { CVPixelBufferLockBaseAddress(image, flags) } != 0 {
        return;
    }
    let plane = |i| {
        let start = CVPixelBufferGetBaseAddressOfPlane(image, i).cast::<u8>().cast_const();
        let (row, rows) = (CVPixelBufferGetBytesPerRowOfPlane(image, i), CVPixelBufferGetHeightOfPlane(image, i));
        // SAFETY: The buffer is locked until after the last use, and the plane has so many rows of so many bytes.
        (!start.is_null()).then(|| Plane { data: unsafe { std::slice::from_raw_parts(start, row * rows) }, row })
    };
    if let (Some(luma), Some(chroma)) = (plane(0), plane(1)) {
        canvas.put(luma, chroma, (CVPixelBufferGetWidth(image), CVPixelBufferGetHeight(image)), cell, whole);
    }
    // SAFETY: It was locked above.
    unsafe { CVPixelBufferUnlockBaseAddress(image, flags) };
}

/// Goes through the shots.
struct Reel<'a> {
    movie: &'a Movie,
    shot: Option<usize>,
    strips: Vec<Strip>,
    last: Option<CFRetained<CVPixelBuffer>>,
    cover: Option<CFRetained<CVPixelBuffer>>,
}

impl Reel<'_> {
    /// Without a shot, the cover, or else the last picture.
    fn at(&mut self, seconds: f64) -> Result<Option<CFRetained<CVPixelBuffer>>, String> {
        let half = 0.5 / f64::from(FPS);
        let index = self.movie.shots.iter().position(|s| (s.from - half..s.to - half).contains(&seconds));
        let Some(shot) = index.map(|i| &self.movie.shots[i]) else {
            (self.shot, self.strips) = (None, Vec::new());
            let first = self.movie.shots.first().map_or(0.0, |s| s.from);
            let last = self.movie.shots.last().map_or(0.0, |s| s.to);
            let outside = seconds < first - half || seconds >= last - half;
            return Ok(self.cover.clone().filter(|_| outside).or_else(|| self.last.clone()));
        };
        let wanted = |at: f64| (at + seconds - shot.from).max(0.0);
        if index != self.shot {
            let open = |(file, at): &(PathBuf, f64)| -> Result<Strip, String> {
                Ok(Strip { pictures: File::open(file)?.whole(wanted(*at))?, now: None, next: None })
            };
            self.strips = shot.films.iter().map(open).collect::<Result<_, _>>()?;
            self.shot = index;
        }
        let mut images = Vec::new();
        for (strip, (_, at)) in self.strips.iter_mut().zip(&shot.films) {
            images.push(strip.at(wanted(*at))?);
        }
        let named = self.movie.labels.iter().filter(|l| (l.from..l.to).contains(&seconds));
        let named: Vec<_> = named.collect();
        if let ([Some(image)], true) = (images.as_slice(), named.is_empty()) {
            // Nothing to do, so it stays in the chip.
            self.last = Some(image.clone());
        } else if images.iter().any(Option::is_some) {
            let mut canvas = Canvas::black();
            for (image, cell) in images.iter().zip(cells(images.len())) {
                if let Some(image) = image {
                    put(&mut canvas, image, cell, images.len() == 1);
                }
            }
            named.iter().for_each(|l| canvas.name(l, seconds));
            self.last = buffer((&canvas.luma, &canvas.chroma), (WIDTH, HEIGHT));
        }
        Ok(self.last.clone())
    }
}

pub fn make(movie: &Movie, out: &Path, progress: &mut dyn FnMut(f32) -> bool) -> Result<(), String> {
    let _ = std::fs::remove_file(out);
    let result = autoreleasepool(|_| write(movie, out, progress));
    if result.is_err() {
        let _ = std::fs::remove_file(out);
    }
    result
}

fn write(movie: &Movie, out: &Path, progress: &mut dyn FnMut(f32) -> bool) -> Result<(), String> {
    const NO: &str = "the system can't write this video";
    let url = NSURL::from_file_path(out).ok_or("this is no file name")?;
    let settings = picture_settings().ok_or(NO)?;
    // Stereo at the rate of the file.
    let sound_settings = numbers(&[
        ("AVFormatIDKey", AAC),
        ("AVNumberOfChannelsKey", 2),
        ("AVSampleRateKey", movie.rate),
        ("AVEncoderBitRateKey", SOUND_BITS),
    ]);
    // SAFETY: Everything is used as its documentation asks, by one thread. Inputs are only added if the writer takes them,
    // and before writing begins.
    let (writer, video, adaptor, audio) = unsafe {
        let writer =
            AVAssetWriter::assetWriterWithURL_fileType_error(&url, AVFileTypeMPEG4.ok_or(NO)?).map_err(|e| words(Some(e)))?;
        // Players can begin before they have all of it.
        writer.setShouldOptimizeForNetworkUse(true);
        let (sees, hears) = (AVMediaTypeVideo.ok_or(NO)?, AVMediaTypeAudio.ok_or(NO)?);
        let video = AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings(sees, Some(&settings));
        let audio = AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings(hears, Some(&sound_settings));
        let adaptor = AVAssetWriterInputPixelBufferAdaptor::assetWriterInputPixelBufferAdaptorWithAssetWriterInput_sourcePixelBufferAttributes(&video, None);
        for input in [&video, &audio] {
            if !writer.canAddInput(input) {
                return Err(NO.into());
            }
            writer.addInput(input);
        }
        if !writer.startWriting() {
            return Err(words(writer.error()));
        }
        writer.startSessionAtSourceTime(CMTime { value: 0, timescale: FPS, flags: CMTimeFlags::Valid, epoch: 0 });
        (writer, video, adaptor, audio)
    };
    let sound = Sound::open(&movie.sound)?;
    let cover = movie.cover.as_ref().and_then(|c| planes(c).and_then(|(l, r)| buffer((&l, &r), (c.width, c.height))));
    let mut reel = Reel { movie, shot: None, strips: Vec::new(), last: None, cover };
    let count = (movie.seconds * f64::from(FPS)).ceil() as i64;
    // The next sound and picture, and how far each has come.
    let (mut heard, mut block, mut silent) = (0.0, None, false);
    let (mut frame, mut moved) = (0i64, Instant::now());
    while frame < count || !silent {
        if !progress(frame as f32 / count.max(1) as f32) {
            // SAFETY: Allowed at any time while writing.
            unsafe { writer.cancelWriting() };
            return Err("canceled".into());
        }
        let step = autoreleasepool(|_| -> Result<bool, String> {
            let mut any = false;
            // SAFETY: Plain getters.
            let ready = unsafe { (video.isReadyForMoreMediaData(), audio.isReadyForMoreMediaData()) };
            let seen = frame as f64 / f64::from(FPS);
            if !silent && ready.1 && (heard <= seen + 0.5 || !ready.0 || frame >= count) {
                if block.is_none() {
                    block = sound.next()?;
                }
                match block.take() {
                    Some(sample) => {
                        // SAFETY: The input is ready.
                        unsafe {
                            heard = seconds(sample.presentation_time_stamp()).unwrap_or(heard);
                            if !audio.appendSampleBuffer(&sample) {
                                return Err(words(writer.error()));
                            }
                        }
                    }
                    None => {
                        silent = true;
                        // SAFETY: Nothing is added any more.
                        unsafe { audio.markAsFinished() };
                    }
                }
                any = true;
            }
            if frame < count && ready.0 {
                if let Some(picture) = reel.at(seen)? {
                    let at = CMTime { value: frame, timescale: FPS, flags: CMTimeFlags::Valid, epoch: 0 };
                    // SAFETY: The input is ready, and times only grow.
                    if !unsafe { adaptor.appendPixelBuffer_withPresentationTime(&picture, at) } {
                        // SAFETY: A plain getter.
                        return Err(words(unsafe { writer.error() }));
                    }
                }
                frame += 1;
                if frame == count {
                    // SAFETY: Nothing is added any more.
                    unsafe { video.markAsFinished() };
                }
                any = true;
            }
            Ok(any)
        })?;
        if step {
            moved = Instant::now();
        } else {
            // SAFETY: Plain getters.
            let (status, error) = unsafe { (writer.status(), writer.error()) };
            if status == AVAssetWriterStatus::Failed || moved.elapsed() > STALLED {
                return Err(words(error));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    let (say, done) = channel();
    let block = RcBlock::new(move || {
        let _ = say.send(());
    });
    // SAFETY: Both inputs are finished. The block may be called from any thread, and the getters come after it.
    unsafe {
        writer.finishWritingWithCompletionHandler(&block);
        let _ = done.recv_timeout(Duration::from_secs(600));
        if writer.status() == AVAssetWriterStatus::Completed { Ok(()) } else { Err(words(writer.error())) }
    }
}
