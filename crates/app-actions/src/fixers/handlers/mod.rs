pub mod crop_image;
pub mod crop_video_bars;
pub mod file_extensions;
pub mod file_name;
pub mod media_formats;

use std::sync::Arc;

use super::FixerEntry;

#[must_use]
pub fn all() -> Vec<FixerEntry> {
    vec![
        Arc::new(file_extensions::FileExtension),
        Arc::new(file_name::FileName),
        Arc::new(media_formats::MediaFormats),
        Arc::new(crop_video_bars::CropVideoBars),
        Arc::new(crop_image::CropImage),
    ]
}
