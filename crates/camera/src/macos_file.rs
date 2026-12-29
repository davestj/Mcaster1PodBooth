// SPDX-License-Identifier: GPL-3.0-or-later
// Reading files is from Mcaster1DSPEncoder2, commit 23ed614.
//! Video files through AVFoundation.

use std::path::Path;

use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2_av_foundation::{
    AVAsset, AVAssetReader, AVAssetReaderOutput, AVAssetReaderStatus, AVAssetReaderTrackOutput, AVAssetTrack, AVMediaTypeVideo,
    AVURLAsset,
};
use objc2_core_foundation::CFRetained;
use objc2_core_media::{CMTime, CMTimeFlags, CMTimeRange};
use objc2_core_video::{CVPixelBuffer, kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange};
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};

use crate::system::{preview, seconds, words};
use crate::{PREVIEW_WIDTH, Picture};

/// For times: divides evenly by all usual numbers of pictures.
const SCALE: i32 = 90_000;

pub struct File {
    asset: Retained<AVAsset>,
    track: Retained<AVAssetTrack>,
    /// Of the picture we ask for.
    size: (usize, usize),
}

pub struct Pictures {
    reader: Retained<AVAssetReader>,
    output: Retained<AVAssetReaderOutput>,
}

impl File {
    /// Can take a moment.
    pub fn open(path: &Path) -> Result<Self, String> {
        std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        autoreleasepool(|_| {
            let url = NSURL::from_file_path(path).ok_or("this is no file name")?;
            let none = || format!("there is no picture in {}", path.display());
            // SAFETY: The address is that of a file, and the rest only reads. It waits until the file has been looked
            // at, which is not done in the thread of a window.
            #[allow(deprecated)]
            unsafe {
                let asset: Retained<AVAsset> = AVURLAsset::URLAssetWithURL_options(&url, None).into_super();
                let track = asset.tracksWithMediaType(AVMediaTypeVideo.ok_or_else(none)?).firstObject().ok_or_else(none)?;
                let size = track.naturalSize();
                if !(size.width >= 1.0 && size.height >= 1.0) {
                    return Err(none());
                }
                let part = (PREVIEW_WIDTH as f64 / size.width).min(1.0);
                // Color has half the size, so both have to be even.
                let even = |v: f64| ((v * part / 2.0).round() as usize).max(1) * 2;
                Ok(Self { asset, track, size: (even(size.width), even(size.height)) })
            }
        })
    }

    /// The pictures from the one that is seen at this second on.
    pub fn pictures(&self, from: f64) -> Result<Pictures, String> {
        self.read(from, &[("Width", self.size.0 as u32), ("Height", self.size.1 as u32)])
    }

    /// The same in full size, for [`Pictures::image`].
    pub fn whole(&self, from: f64) -> Result<Pictures, String> {
        self.read(from, &[])
    }

    fn read(&self, from: f64, more: &[(&str, u32)]) -> Result<Pictures, String> {
        // Settings of the system, whose names are the same as their values.
        let list: Vec<_> =
            [("PixelFormatType", kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange)].iter().chain(more).copied().collect();
        let names: Vec<_> = list.iter().map(|(n, _)| NSString::from_str(n)).collect();
        let names: Vec<&NSString> = names.iter().map(|n| &**n).collect();
        let values: Vec<Retained<AnyObject>> = list.iter().map(|(_, v)| NSNumber::new_u32(*v).into()).collect();
        autoreleasepool(|_| {
            let wanted = NSDictionary::from_retained_objects(&names, &values);
            // SAFETY: The settings are some that this class knows. The output is new, belongs to a track of this asset,
            // and is added before reading starts. The end of the range is open.
            unsafe {
                let output: Retained<AVAssetReaderOutput> =
                    AVAssetReaderTrackOutput::assetReaderTrackOutputWithTrack_outputSettings(&self.track, Some(&wanted))
                        .into_super();
                output.setAlwaysCopiesSampleData(false);
                let reader = AVAssetReader::assetReaderWithAsset_error(&self.asset).map_err(|e| words(Some(e)))?;
                if !reader.canAddOutput(&output) {
                    return Err("the system can't show this file".into());
                }
                reader.addOutput(&output);
                let start = CMTime {
                    value: (from.max(0.0) * f64::from(SCALE)) as i64,
                    timescale: SCALE,
                    flags: CMTimeFlags::Valid,
                    epoch: 0,
                };
                let end = CMTime { value: 0, timescale: 0, flags: CMTimeFlags::Valid | CMTimeFlags::PositiveInfinity, epoch: 0 };
                reader.setTimeRange(CMTimeRange { start, duration: end });
                if !reader.startReading() {
                    return Err(words(reader.error()));
                }
                Ok(Pictures { reader, output })
            }
        })
    }
}

impl Pictures {
    /// The next picture as the system has it, and its second. `None` at the end.
    pub fn image(&mut self) -> Result<Option<(f64, CFRetained<CVPixelBuffer>)>, String> {
        autoreleasepool(|_| {
            loop {
                // SAFETY: Reading has started, and only this thread reads.
                let Some(sample) = (unsafe { self.output.copyNextSampleBuffer() }) else {
                    // SAFETY: Plain getters.
                    let (status, error) = unsafe { (self.reader.status(), self.reader.error()) };
                    return if status == AVAssetReaderStatus::Failed { Err(words(error)) } else { Ok(None) };
                };
                // SAFETY: Plain getters. Some buffers only carry a note.
                let (image, at) = unsafe { (sample.image_buffer(), sample.presentation_time_stamp()) };
                if let (Some(image), Some(at)) = (image, seconds(at)) {
                    return Ok(Some((at, image)));
                }
            }
        })
    }

    /// The next picture for the window. `wanted` says whether it is needed, which saves the work for those that are
    /// skipped.
    pub fn next(&mut self, wanted: impl Fn(f64) -> bool) -> Result<Option<(f64, Option<Picture>)>, String> {
        Ok(self.image()?.map(|(at, image)| (at, if wanted(at) { preview(&image) } else { None })))
    }
}

impl Drop for Pictures {
    fn drop(&mut self) {
        // SAFETY: Allowed at any time.
        unsafe { self.reader.cancelReading() };
    }
}
