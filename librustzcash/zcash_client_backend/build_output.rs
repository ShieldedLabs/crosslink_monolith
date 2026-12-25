//! Preserve unchanged generated source timestamps across build configurations.

use std::{fs, io, path::Path};

pub(crate) fn copy_if_changed(source: &Path, destination: &Path) -> io::Result<()> {
    let generated = fs::read(source)?;
    if fs::read(destination).is_ok_and(|existing| existing == generated) {
        return Ok(());
    }
    fs::write(destination, generated)
}

#[cfg(test)]
mod tests {
    use std::{fs, fs::FileTimes, time::SystemTime};

    use proptest::prelude::*;
    use tempfile::tempdir;

    use super::copy_if_changed;

    proptest! {
        #[test]
        fn identical_output_preserves_timestamp(exp_content in any::<Vec<u8>>()) {
            let directory = tempdir().unwrap();
            let source = directory.path().join("generated.rs");
            let destination = directory.path().join("checked_in.rs");
            fs::write(&source, &exp_content).unwrap();
            fs::write(&destination, &exp_content).unwrap();
            let file = fs::OpenOptions::new().write(true).open(&destination).unwrap();
            let times = FileTimes::new().set_modified(SystemTime::UNIX_EPOCH);
            file.set_times(times).unwrap();
            let exp_modified = fs::metadata(&destination).unwrap().modified().unwrap();

            let result = copy_if_changed(&source, &destination);

            prop_assert!(result.is_ok());
            prop_assert_eq!(fs::read(&destination).unwrap(), exp_content);
            prop_assert_eq!(fs::metadata(&destination).unwrap().modified().unwrap(), exp_modified);
        }

        #[test]
        fn changed_same_length_output_is_replaced(first in any::<u8>(), tail in any::<Vec<u8>>()) {
            let directory = tempdir().unwrap();
            let source = directory.path().join("generated.rs");
            let destination = directory.path().join("checked_in.rs");
            let mut exp_content = tail.clone();
            exp_content.push(first);
            let mut previous = tail;
            previous.push(!first);
            fs::write(&source, &exp_content).unwrap();
            fs::write(&destination, previous).unwrap();

            let result = copy_if_changed(&source, &destination);

            prop_assert!(result.is_ok());
            prop_assert_eq!(fs::read(&destination).unwrap(), exp_content);
        }

        #[test]
        fn missing_output_is_created(exp_content in any::<Vec<u8>>()) {
            let directory = tempdir().unwrap();
            let source = directory.path().join("generated.rs");
            let destination = directory.path().join("checked_in.rs");
            fs::write(&source, &exp_content).unwrap();

            let result = copy_if_changed(&source, &destination);

            prop_assert!(result.is_ok());
            prop_assert_eq!(fs::read(&destination).unwrap(), exp_content);
        }

        #[test]
        fn missing_source_preserves_destination(exp_content in any::<Vec<u8>>()) {
            let directory = tempdir().unwrap();
            let source = directory.path().join("missing.rs");
            let destination = directory.path().join("checked_in.rs");
            fs::write(&destination, &exp_content).unwrap();

            let result = copy_if_changed(&source, &destination);

            prop_assert!(result.is_err());
            prop_assert_eq!(fs::read(&destination).unwrap(), exp_content);
        }
    }
}
