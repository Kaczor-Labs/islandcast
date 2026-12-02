// Ported from Tinycast, Tinycast/Features/Dictation/Helper/ParakeetRecognizer.swift
// and DictationTensor.swift, commit ea30b309809b1337a7716c4239a28a119d831fc5,
// AGPL-3.0-or-later.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use block2::StackBlock;
use islandcast_core::dictation::{MAX_SAMPLES, chunk_ranges};
use islandcast_core::downloads_extras::speech::{DIRECTORY, ModelProgress};
use islandcast_core::downloads_extras::speech_use::{SpeechLease, SpeechUse, UserSpeech};
use islandcast_core::downloads_extras::{Cancellation, media::Error};
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{
    AnyThread,
    rc::{Retained, autoreleasepool},
};
use objc2_core_ml::{
    MLComputeUnits, MLDictionaryFeatureProvider, MLFeatureProvider, MLFeatureValue, MLModel,
    MLModelConfiguration, MLMultiArray, MLMultiArrayDataType,
};
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSObject, NSString, NSURL};

use super::{downloads::Speech, model_download};

const WINDOW: usize = 240_000;
const MINIMUM: usize = 1_600;
const MAXIMUM: usize = MAX_SAMPLES;
const BLANK: i32 = 8192;

/// The selected, offline Parakeet Ultra model backed by Core ML.
pub struct ManagedParakeet {
    root: PathBuf,
    access: SpeechUse,
    progress: Box<dyn FnMut(Option<ModelProgress>) + Send>,
    recognizer: Option<Recognizer>,
    lease: Option<SpeechLease>,
}

impl std::fmt::Debug for ManagedParakeet {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ManagedParakeet")
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

impl ManagedParakeet {
    /// Uses an app-supplied cache directory, shared gate and model-download notice sink.
    pub fn new(
        root: PathBuf,
        access: SpeechUse,
        progress: impl FnMut(Option<ModelProgress>) + Send + 'static,
    ) -> Self {
        Self {
            root,
            access,
            progress: Box::new(progress),
            recognizer: None,
            lease: None,
        }
    }

    /// Reports whether all required model components are already installed.
    pub fn is_installed(&self) -> bool {
        model_download::installed(&self.root.join(DIRECTORY))
    }
}

/// Reports whether the pinned model is present in the supplied cache.
pub fn installed(root: &Path) -> bool {
    model_download::installed(&root.join(DIRECTORY))
}

/// Installs the pinned model for a user request without loading the engine.
///
/// # Errors
/// Returns an error when the transfer was cancelled or the model could not be verified.
pub fn prepare(
    root: &Path,
    cancellation: &Cancellation,
    progress: impl FnMut(Option<ModelProgress>),
) -> Result<(), Error> {
    model_download::install(root, cancellation, progress).map_err(|error| {
        if matches!(error, model_download::Error::Cancelled) {
            Error::Cancelled
        } else {
            Error::Model
        }
    })
}

/// Removes only the pinned model directory from the supplied cache.
///
/// # Errors
/// Returns a filesystem error if deleting the installed directory fails.
pub fn remove(root: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(root.join(DIRECTORY)) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

impl Speech for ManagedParakeet {
    fn acquire(&mut self, cancellation: &Cancellation) -> Result<(), Error> {
        let generation = self.access.before_preparing()?;
        model_download::install(&self.root, cancellation, &mut self.progress).map_err(|error| {
            match error {
                model_download::Error::Cancelled => Error::Cancelled,
                // A download in another instance can be retried from the held queue.
                _ => Error::Model,
            }
        })?;
        let lease = self.access.acquire(generation)?;
        lease.check(cancellation)?;
        let recognizer = autoreleasepool(|_| Recognizer::load(&self.root.join(DIRECTORY)))?;
        lease.check(cancellation)?;
        self.recognizer = Some(recognizer);
        self.lease = Some(lease);
        Ok(())
    }

    fn recognize(&mut self, chunk: &Path, cancellation: &Cancellation) -> Result<String, Error> {
        self.check(cancellation)?;
        self.recognize_samples(&wave(chunk)?, cancellation)
    }

    fn release(&mut self) {
        self.recognizer = None;
        self.lease = None;
    }
}

impl ManagedParakeet {
    pub(crate) fn check(&self, cancellation: &Cancellation) -> Result<(), Error> {
        self.lease.as_ref().ok_or(Error::Model)?.check(cancellation)
    }

    pub(crate) fn recognize_samples(
        &self,
        samples: &[f32],
        cancellation: &Cancellation,
    ) -> Result<String, Error> {
        let recognizer = self.recognizer.as_ref().ok_or(Error::Model)?;
        let lease = self.lease.as_ref().ok_or(Error::Model)?;
        lease.check(cancellation)?;
        decode_samples(recognizer, samples, || lease.check(cancellation))
    }
}

/// Uses the installed model for in-memory user speech after the download worker yields.
///
/// # Errors
/// Returns an error if cancelled or if Core ML cannot load or decode the recording.
pub fn transcribe_dictation(
    root: &Path,
    user: UserSpeech,
    samples: &[f32],
    cancellation: &Cancellation,
) -> Result<String, Error> {
    let check = || {
        if cancellation.is_cancelled() {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    };
    check()?;
    if samples.len() < MINIMUM {
        return Ok(String::new());
    }
    user.wait_for_worker();
    check()?;
    // One pool for load, decode and drop, so `-[MLModel dealloc]` autoreleases drain here.
    autoreleasepool(|_| {
        let recognizer = Recognizer::load(&root.join(DIRECTORY))?;
        decode_samples(&recognizer, samples, check)
    })
}

/// A Core ML recognizer owned by a worker for one speech grant.
pub struct WorkerModel(Recognizer);

impl std::fmt::Debug for WorkerModel {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WorkerModel")
            .finish_non_exhaustive()
    }
}

impl WorkerModel {
    /// Loads the installed model. The caller must already own the speech grant.
    pub fn open(root: &Path) -> Result<Self, Error> {
        autoreleasepool(|_| Recognizer::load(&root.join(DIRECTORY))).map(Self)
    }

    /// Transcribes a bounded batch, checking for cancellation between model predictions.
    pub fn recognize(&self, samples: &[f32], cancellation: &Cancellation) -> Result<String, Error> {
        decode_samples(&self.0, samples, || {
            if cancellation.is_cancelled() {
                Err(Error::Cancelled)
            } else {
                Ok(())
            }
        })
    }
}

fn decode_samples(
    recognizer: &Recognizer,
    samples: &[f32],
    check: impl Fn() -> Result<(), Error>,
) -> Result<String, Error> {
    let mut texts = Vec::new();
    for range in chunk_ranges(samples, WINDOW).filter(|range| range.len() >= MINIMUM) {
        let text = autoreleasepool(|_| recognizer.decode(&samples[range], &check))?;
        if !text.is_empty() {
            texts.push(text);
        }
    }
    check()?;
    Ok(texts.join(" "))
}

struct Recognizer {
    preprocessor: Retained<MLModel>,
    encoder: Retained<MLModel>,
    decoder: Retained<MLModel>,
    joint: Retained<MLModel>,
    vocabulary: BTreeMap<i32, String>,
}

impl Recognizer {
    fn load(directory: &Path) -> Result<Self, Error> {
        let raw = std::fs::read(directory.join("parakeet_vocab.json")).map_err(|_| Error::Model)?;
        let pieces =
            serde_json::from_slice::<BTreeMap<String, String>>(&raw).map_err(|_| Error::Model)?;
        let mut vocabulary = BTreeMap::new();
        for (key, value) in pieces {
            let id: i32 = key.parse().map_err(|_| Error::Model)?;
            if id.to_string() != key {
                return Err(Error::Model);
            }
            vocabulary.insert(id, value);
        }
        let load = |name, units| {
            let path = directory.join(name);
            let url = NSURL::fileURLWithPath_isDirectory(
                &NSString::from_str(path.to_str().ok_or(Error::Model)?),
                true,
            );
            // SAFETY: the configuration is owned here and the URL refers to one compiled model.
            unsafe {
                let configuration = MLModelConfiguration::init(MLModelConfiguration::alloc());
                configuration.setComputeUnits(units);
                MLModel::modelWithContentsOfURL_configuration_error(&url, &configuration)
                    .map_err(|_| Error::Model)
            }
        };
        Ok(Self {
            preprocessor: load("Preprocessor.mlmodelc", MLComputeUnits::CPUOnly)?,
            encoder: load("Encoder.mlmodelc", MLComputeUnits::CPUAndNeuralEngine)?,
            decoder: load("Decoder.mlmodelc", MLComputeUnits::CPUAndNeuralEngine)?,
            joint: load(
                "JointDecisionv3.mlmodelc",
                MLComputeUnits::CPUAndNeuralEngine,
            )?,
            vocabulary,
        })
    }

    fn decode(
        &self,
        samples: &[f32],
        check: impl Fn() -> Result<(), Error>,
    ) -> Result<String, Error> {
        check()?;
        let audio = FloatArray::zeros(&[1, WINDOW])?;
        audio.write(samples)?;
        let sample_count = integer(samples.len() as i32, &[1])?;
        let mel = predict(
            &self.preprocessor,
            [
                ("audio_signal", &audio.array),
                ("audio_length", &sample_count),
            ],
        )?;
        check()?;
        let mel_array = feature(&mel, "mel")?;
        let mel_length = feature(&mel, "mel_length")?;
        let encoded = predict(
            &self.encoder,
            [("mel", &mel_array), ("mel_length", &mel_length)],
        )?;
        let features = feature(&encoded, "encoder")?;
        let length = usize::try_from(first(feature(&encoded, "encoder_length")?.as_ref())?)
            .map_err(|_| incompatible())?;
        // SAFETY: Core ML returns the shape of the retained output array.
        let shape: Vec<_> = unsafe { features.shape() }
            .iter()
            .map(|dim| dim.unsignedIntegerValue())
            .collect();
        let [1, 1024, width] = shape.as_slice() else {
            return Err(incompatible());
        };
        if length == 0 || length > *width || *width > WINDOW {
            return Err(incompatible());
        }
        let vectors = FloatArray::zeros(&shape)?;
        // SAFETY: destination has the same logical shape and Core ML converts the output's data type.
        unsafe { features.transferToMultiArray(&vectors.array) };
        let mut hidden = FloatArray::zeros(&[2, 1, 640])?.array;
        let mut cell = FloatArray::zeros(&[2, 1, 640])?.array;
        let target_length = integer(1, &[1])?;
        let mut advance = |token| {
            check()?;
            let target = integer(token, &[1, 1])?;
            let output = predict(
                &self.decoder,
                [
                    ("targets", &target),
                    ("target_length", &target_length),
                    ("h_in", &hidden),
                    ("c_in", &cell),
                ],
            )?;
            hidden = feature(&output, "h_out")?;
            cell = feature(&output, "c_out")?;
            feature(&output, "decoder")
        };
        let mut projection = advance(BLANK)?;
        let frame = FloatArray::zeros(&[1, 1024, 1])?;
        let mut values = [0.0; 1024];
        let mut time = 0;
        let mut emissions = 0;
        let mut text = String::new();
        while time < length {
            check()?;
            vectors.frame(*width, time, &mut values)?;
            frame.write(&values)?;
            let (token, duration) = autoreleasepool(|_| {
                let decision = predict(
                    &self.joint,
                    [
                        ("encoder_step", &frame.array),
                        ("decoder_step", &projection),
                    ],
                )?;
                Ok::<_, Error>((
                    first(feature(&decision, "token_id")?.as_ref())?,
                    first(feature(&decision, "duration")?.as_ref())?,
                ))
            })?;
            if !(0..=BLANK).contains(&token) || !(0..=4).contains(&duration) {
                return Err(incompatible());
            }
            if token != BLANK {
                if let Some(piece) = self
                    .vocabulary
                    .get(&token)
                    .filter(|piece| !piece.starts_with("<|"))
                {
                    text.push_str(piece);
                }
                projection = autoreleasepool(|_| advance(token))?;
                emissions += 1;
            }
            let step = if token == BLANK || emissions >= 10 {
                duration.max(1)
            } else {
                duration
            };
            if step > 0 {
                time += step as usize;
                emissions = 0;
            }
        }
        Ok(text.replace('▁', " ").trim().to_owned())
    }
}

struct FloatArray {
    array: Retained<MLMultiArray>,
    count: usize,
    strides: Vec<usize>,
}

impl FloatArray {
    fn zeros(shape: &[usize]) -> Result<Self, Error> {
        let array = tensor(shape, MLMultiArrayDataType::Float32)?;
        let mut strides = Vec::with_capacity(shape.len());
        let mut count = 1_usize;
        for dimension in shape.iter().rev() {
            strides.push(count);
            count = count.checked_mul(*dimension).ok_or_else(incompatible)?;
        }
        strides.reverse();
        let storage = Self {
            array,
            count,
            strides,
        };
        storage.write(&[])?;
        Ok(storage)
    }

    fn write(&self, values: &[f32]) -> Result<(), Error> {
        if values.len() > self.count {
            return Err(incompatible());
        }
        let wrote = Cell::new(false);
        let write = StackBlock::new(
            |ptr: std::ptr::NonNull<std::ffi::c_void>,
             size: isize,
             strides: std::ptr::NonNull<NSArray<NSNumber>>| {
                // SAFETY: the stride array and buffer are valid only for this callback.
                let strides = unsafe { strides.as_ref() };
                if size < 0
                    || (size as usize) / std::mem::size_of::<f32>() < self.count
                    || !strides
                        .iter()
                        .map(|value| value.unsignedIntegerValue())
                        .eq(self.strides.iter().copied())
                {
                    return;
                }
                // SAFETY: the callback borrows mutable Float32 storage and the byte count and layout
                // were checked. The input comes from independent Rust storage.
                unsafe {
                    let ptr = ptr.cast::<f32>().as_ptr();
                    std::ptr::copy_nonoverlapping(values.as_ptr(), ptr, values.len());
                    ptr.add(values.len())
                        .write_bytes(0, self.count - values.len());
                }
                wrote.set(true);
            },
        );
        // SAFETY: Core ML calls this synchronous block with its own mutable buffer.
        unsafe { self.array.getMutableBytesWithHandler(&write) };
        wrote.get().then_some(()).ok_or_else(incompatible)
    }

    fn frame(&self, width: usize, time: usize, target: &mut [f32]) -> Result<(), Error> {
        if width == 0 || time >= width || target.len() > self.count / width {
            return Err(incompatible());
        }
        let target = RefCell::new(target);
        let read = Cell::new(false);
        let gather = StackBlock::new(|ptr: std::ptr::NonNull<std::ffi::c_void>, size: isize| {
            if size < 0 || (size as usize) / std::mem::size_of::<f32>() < self.count {
                return;
            }
            // SAFETY: the known contiguous Float32 storage remains valid in this callback.
            let values =
                unsafe { std::slice::from_raw_parts(ptr.cast::<f32>().as_ptr(), self.count) };
            for (channel, sample) in target.borrow_mut().iter_mut().enumerate() {
                *sample = values[channel * width + time];
            }
            read.set(true);
        });
        // SAFETY: the synchronous callback reads the validated Float32 buffer only in scope.
        unsafe { self.array.getBytesWithHandler(&gather) };
        read.get().then_some(()).ok_or_else(incompatible)
    }
}

fn tensor(shape: &[usize], kind: MLMultiArrayDataType) -> Result<Retained<MLMultiArray>, Error> {
    let shape: Vec<_> = shape
        .iter()
        .map(|&size| NSNumber::new_usize(size))
        .collect();
    // SAFETY: shape contains positive model dimensions and kind is one of Core ML's types.
    unsafe {
        MLMultiArray::initWithShape_dataType_error(
            MLMultiArray::alloc(),
            &NSArray::from_retained_slice(&shape),
            kind,
        )
    }
    .map_err(|_| incompatible())
}

fn integer(value: i32, shape: &[usize]) -> Result<Retained<MLMultiArray>, Error> {
    let array = tensor(shape, MLMultiArrayDataType::Int32)?;
    // SAFETY: the supplied shape has one element of Int32 storage.
    unsafe { array.setObject_atIndexedSubscript(&NSNumber::new_i32(value), 0) };
    Ok(array)
}

fn first(array: &MLMultiArray) -> Result<i32, Error> {
    // SAFETY: verify the array's first element exists before reading it.
    unsafe {
        if array.count() == 0 {
            return Err(incompatible());
        }
        Ok(array.objectAtIndexedSubscript(0).intValue())
    }
}

fn predict<const N: usize>(
    model: &MLModel,
    inputs: [(&str, &MLMultiArray); N],
) -> Result<Retained<ProtocolObject<dyn MLFeatureProvider>>, Error> {
    let keys: [_; N] = std::array::from_fn(|index| NSString::from_str(inputs[index].0));
    // SAFETY: each tensor matches the declared feature type and remains retained by its feature value.
    unsafe {
        let values = inputs.map(|(_, tensor)| {
            Retained::into_super(MLFeatureValue::featureValueWithMultiArray(tensor))
        });
        let keys = keys.each_ref().map(|key| &**key);
        let values: [Retained<AnyObject>; N] =
            values.map(|value: Retained<NSObject>| Retained::into_super(value));
        let dictionary = NSDictionary::from_retained_objects(&keys, &values);
        let provider = MLDictionaryFeatureProvider::initWithDictionary_error(
            MLDictionaryFeatureProvider::alloc(),
            &dictionary,
        )
        .map_err(|_| incompatible())?;
        model
            .predictionFromFeatures_error(ProtocolObject::from_ref(&*provider))
            .map_err(|error| Error::Speech(error.localizedDescription().to_string()))
    }
}

fn feature(
    provider: &ProtocolObject<dyn MLFeatureProvider>,
    key: &str,
) -> Result<Retained<MLMultiArray>, Error> {
    // SAFETY: asks a retained feature provider for a typed output, which can be absent.
    unsafe {
        provider
            .featureValueForName(&NSString::from_str(key))
            .and_then(|value| value.multiArrayValue())
    }
    .ok_or_else(incompatible)
}

fn incompatible() -> Error {
    Error::Speech("the model returned incompatible tensors".into())
}

fn wave(path: &Path) -> Result<Vec<f32>, Error> {
    let mut file = std::fs::File::open(path).map_err(|_| Error::Audio)?;
    let mut riff = [0; 12];
    file.read_exact(&mut riff).map_err(|_| Error::Audio)?;
    if &riff[..4] != b"RIFF" || &riff[8..] != b"WAVE" {
        return Err(Error::Audio);
    }
    let mut valid = false;
    loop {
        let mut chunk = [0; 8];
        file.read_exact(&mut chunk).map_err(|_| Error::Audio)?;
        let size = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]) as usize;
        let remaining = match &chunk[..4] {
            b"fmt " if size >= 16 => {
                let mut fmt = [0; 16];
                file.read_exact(&mut fmt).map_err(|_| Error::Audio)?;
                valid = fmt[..8] == [1, 0, 1, 0, 0x80, 0x3e, 0, 0] && fmt[14..] == [16, 0];
                size - 16
            }
            b"data" if valid && size > 0 && size <= MAXIMUM * 2 && size.is_multiple_of(2) => {
                let mut bytes = vec![0; size];
                file.read_exact(&mut bytes).map_err(|_| Error::Audio)?;
                return Ok(bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|pair| f32::from(i16::from_le_bytes(*pair)) / 32768.0)
                    .collect());
            }
            b"data" => return Err(Error::Audio),
            _ => size,
        };
        use std::io::Seek;
        file.seek_relative((remaining + size % 2) as i64)
            .map_err(|_| Error::Audio)?;
    }
}
