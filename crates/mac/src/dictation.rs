// Ported from Tinycast c2690533874e22df6bef89e8288b2e4e246bc258 (AGPL-3.0-or-later):
// Tinycast/Features/Dictation/Service/DictationCapture.swift.
mod delivery;
mod volume;

use std::mem::size_of;
use std::ptr::{self, NonNull};
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::time::Duration;

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchQueueAttr};
use islandcast_core::dictation::{Audio, SAMPLE_RATE};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyObject, Bool, ProtocolObject};
use objc2::{AnyThread, DefinedClass, define_class, msg_send};
use objc2_av_foundation::{
    AVAuthorizationStatus, AVCaptureAudioDataOutput, AVCaptureAudioDataOutputSampleBufferDelegate,
    AVCaptureConnection, AVCaptureDevice, AVCaptureDeviceInput, AVCaptureOutput, AVCaptureSession,
    AVMediaTypeAudio,
};
use objc2_core_audio_types::{
    AudioBuffer, AudioBufferList, kAudioFormatFlagIsBigEndian, kAudioFormatFlagIsFloat,
    kAudioFormatLinearPCM,
};
use objc2_core_foundation::CFRetained;
use objc2_core_media::{
    CMAudioFormatDescriptionGetStreamBasicDescription, CMSampleBuffer,
    kCMSampleBufferFlag_AudioBufferList_Assure16ByteAlignment,
};
use objc2_foundation::{NSDictionary, NSNumber, NSObject, NSObjectProtocol, NSString};

pub use delivery::{copy_transcript, paste_transcript};
pub use volume::{Ducking, duck, recover_volume};

#[link(name = "AVFAudio", kind = "framework")]
unsafe extern "C" {
    static AVFormatIDKey: &'static NSString;
    static AVSampleRateKey: &'static NSString;
    static AVNumberOfChannelsKey: &'static NSString;
    static AVLinearPCMBitDepthKey: &'static NSString;
    static AVLinearPCMIsFloatKey: &'static NSString;
    static AVLinearPCMIsNonInterleaved: &'static NSString;
}

#[derive(Debug)]
pub enum Command {
    Finish,
    Cancel,
    Permission(bool),
    InvalidFormat,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Microphone access is required for Dictation.")]
    Permission,
    #[error("Could not start the default microphone.")]
    Unavailable,
    #[error("Dictation cancelled.")]
    Cancelled,
}

struct Samples {
    audio: Mutex<Audio>,
    commands: Sender<Command>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[ivars = Samples]
    struct Collector;

    unsafe impl NSObjectProtocol for Collector {}

    // SAFETY: The delegate uses only synchronized Rust state on the supplied serial queue.
    unsafe impl AVCaptureAudioDataOutputSampleBufferDelegate for Collector {
        #[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
        fn received(&self, _: &AVCaptureOutput, buffer: &CMSampleBuffer, _: &AVCaptureConnection) {
            if !is_dictation_pcm(buffer) {
                let _ = self.ivars().commands.send(Command::InvalidFormat);
                return;
            }
            let mut retained = ptr::null_mut();
            let mut list = AudioBufferList {
                mNumberBuffers: 1,
                mBuffers: [AudioBuffer {
                    mNumberChannels: 0,
                    mDataByteSize: 0,
                    mData: ptr::null_mut(),
                }],
            };
            // SAFETY: The capture output is configured for one interleaved Float32 channel.
            // Core Media fills the initialized list and returns ownership of the backing block.
            let status = unsafe {
                buffer.audio_buffer_list_with_retained_block_buffer(
                    ptr::null_mut(),
                    &mut list,
                    size_of::<AudioBufferList>(),
                    None,
                    None,
                    kCMSampleBufferFlag_AudioBufferList_Assure16ByteAlignment,
                    &mut retained,
                )
            };
            // SAFETY: A non-null out parameter is a retained Core Media block.
            let block = NonNull::new(retained).map(|block| unsafe { CFRetained::from_raw(block) });
            let data = list.mBuffers[0];
            let bytes = data.mDataByteSize as usize;
            if status != 0
                || block.is_none()
                || list.mNumberBuffers != 1
                || data.mNumberChannels != 1
                || data.mData.is_null()
                || !data.mData.cast::<f32>().is_aligned()
                || !bytes.is_multiple_of(size_of::<f32>())
            {
                return;
            }
            // SAFETY: The non-null block keeps this aligned, mono PCM storage alive until copied.
            let samples = unsafe {
                std::slice::from_raw_parts(data.mData.cast::<f32>(), bytes / size_of::<f32>())
            };
            if self
                .ivars()
                .audio
                .lock()
                .expect("dictation audio lock")
                .push(samples)
            {
                let _ = self.ivars().commands.send(Command::Finish);
            }
        }
    }
);

fn is_dictation_pcm(buffer: &CMSampleBuffer) -> bool {
    // SAFETY: The sample buffer and its retained format stay alive while the descriptor is read.
    let Some(format) = (unsafe { buffer.format_description() }) else {
        return false;
    };
    let description =
        unsafe { CMAudioFormatDescriptionGetStreamBasicDescription(&format).as_ref() };
    description.is_some_and(|description| {
        description.mFormatID == kAudioFormatLinearPCM
            && description.mSampleRate == SAMPLE_RATE as f64
            && description.mChannelsPerFrame == 1
            && description.mBytesPerFrame == 4
            && description.mBitsPerChannel == 32
            && description.mFormatFlags & (kAudioFormatFlagIsFloat | kAudioFormatFlagIsBigEndian)
                == kAudioFormatFlagIsFloat
    })
}

/// Captures the default mic until release, cancellation, or the five-minute limit.
/// Call on a dedicated worker. The permission prompt is only reached from a recording request.
///
/// # Errors
/// Returns an error if access is denied, capture is unavailable or the recording is cancelled.
pub fn record(
    folder: &std::path::Path,
    commands: Sender<Command>,
    receive: Receiver<Command>,
) -> Result<Vec<f32>, Error> {
    autoreleasepool(|_| {
        // SAFETY: This is AVFoundation's shared audio media type.
        let audio = unsafe { AVMediaTypeAudio }.ok_or(Error::Unavailable)?;
        // SAFETY: The media type is an AVFoundation constant and the asynchronous block owns a sender.
        match unsafe { AVCaptureDevice::authorizationStatusForMediaType(audio) } {
            AVAuthorizationStatus::Authorized => {}
            AVAuthorizationStatus::NotDetermined => {
                let send = commands.clone();
                let permission = RcBlock::new(move |granted: Bool| {
                    let _ = send.send(Command::Permission(granted.as_bool()));
                });
                // SAFETY: AVFoundation copies the block for the permission request.
                unsafe {
                    AVCaptureDevice::requestAccessForMediaType_completionHandler(audio, &permission)
                };
                match receive.recv() {
                    Ok(Command::Permission(true)) => {}
                    Ok(Command::Permission(false)) => return Err(Error::Permission),
                    Ok(Command::Finish) => return Ok(Vec::new()),
                    _ => return Err(Error::Cancelled),
                }
            }
            _ => return Err(Error::Permission),
        }
        match receive.try_recv() {
            Ok(Command::Cancel) => return Err(Error::Cancelled),
            Ok(Command::Finish) => return Ok(Vec::new()),
            _ => {}
        }
        // SAFETY: The media type remains valid throughout the device lookup.
        let device = unsafe { AVCaptureDevice::defaultDeviceWithMediaType(audio) }
            .ok_or(Error::Unavailable)?;
        // SAFETY: The device is a live input selected by AVFoundation.
        let input = unsafe { AVCaptureDeviceInput::deviceInputWithDevice_error(&device) }
            .map_err(|_| Error::Unavailable)?;
        // SAFETY: NSObject initialization is performed with the delegate's Rust ivars set.
        let collector: Retained<Collector> = unsafe {
            msg_send![
                super(Collector::alloc().set_ivars(Samples {
                    audio: Mutex::default(),
                    commands
                })),
                init
            ]
        };
        let queue = DispatchQueue::new(
            "com.islandcast.dictation.capture",
            DispatchQueueAttr::SERIAL,
        );
        // SAFETY: The SDK constants are retained for the lifetime of the framework.
        let keys = unsafe {
            [
                AVFormatIDKey,
                AVSampleRateKey,
                AVNumberOfChannelsKey,
                AVLinearPCMBitDepthKey,
                AVLinearPCMIsFloatKey,
                AVLinearPCMIsNonInterleaved,
            ]
        };
        let values = [
            NSNumber::new_u32(kAudioFormatLinearPCM),
            NSNumber::new_u32(SAMPLE_RATE as u32),
            NSNumber::new_u32(1),
            NSNumber::new_u32(32),
            NSNumber::new_bool(true),
            NSNumber::new_bool(false),
        ];
        let settings = NSDictionary::from_slices(
            &keys,
            &values.each_ref().map(|value| -> &AnyObject { value }),
        );
        // SAFETY: The capture worker owns the session; both delegate and serial queue outlive capture.
        let (session, output) = unsafe {
            let session = AVCaptureSession::new();
            let output = AVCaptureAudioDataOutput::new();
            output.setAudioSettings(Some(&settings));
            if !session.canAddInput(&input) || !session.canAddOutput(&output) {
                return Err(Error::Unavailable);
            }
            session.addInput(&input);
            session.addOutput(&output);
            output.setSampleBufferDelegate_queue(
                Some(ProtocolObject::from_ref(&*collector)),
                Some(&queue),
            );
            session.startRunning();
            if !session.isRunning() {
                output.setSampleBufferDelegate_queue(None, None);
                return Err(Error::Unavailable);
            }
            (session, output)
        };
        let (ducking, stop) = match receive.try_recv() {
            Ok(command) => (None, Ok(command)),
            Err(TryRecvError::Empty) => (
                volume::duck(folder),
                receive.recv_timeout(Duration::from_secs(5 * 60)),
            ),
            Err(TryRecvError::Disconnected) => (None, Err(RecvTimeoutError::Disconnected)),
        };
        // SAFETY: This is the same worker and session that started capture.
        unsafe {
            session.stopRunning();
            output.setSampleBufferDelegate_queue(None, None);
        }
        queue.exec_sync(|| {});
        drop(ducking);
        match stop {
            Ok(Command::Finish) | Err(RecvTimeoutError::Timeout) => {}
            Ok(Command::InvalidFormat) => return Err(Error::Unavailable),
            _ => return Err(Error::Cancelled),
        }
        let audio = std::mem::take(
            &mut *collector
                .ivars()
                .audio
                .lock()
                .expect("dictation audio lock"),
        );
        Ok(audio.into_samples())
    })
}
