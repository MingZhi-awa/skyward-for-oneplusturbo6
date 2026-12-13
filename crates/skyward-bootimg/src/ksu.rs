//! KernelSU as a loadable module, into a boot image: the wrapper that the
//! first start of the system runs in `init`'s place, and the module it
//! loads before the system's own init takes over.
//!
//! The wrapper is `init` in the ramdisk, and the init the image held is
//! renamed beside it: the kernel runs what is called `init`, so the name is
//! the whole of the switch. The module lies at the root of the ramdisk for
//! the wrapper to find it by name.
//!
//! The modules are built for the kernels of Android 15, 16 and 17. They
//! come from SukiSU Nova's release, kept compressed here: the three are
//! 578 KiB packed against 2.4 MiB as they are.

use crate::image::BootImage;
use crate::ramdisk::Ramdisk;
use anyhow::{anyhow, ensure, Context, Result};
use std::io::Cursor;

/// The kernel module interfaces the modules here are built for, named as
/// Android names the kernels of its own releases.
pub const KMIS: [&str; 3] = ["android15-6.6", "android16-6.12", "android17-6.18"];

/// What the systems of those releases, in the order of [`KMIS`].
const ANDROIDS: [&str; 3] = ["android15", "android16", "android17"];

/// The wrapper, as `init`, packed as xz.
const KSUINIT: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../resources/lkm/ksuinit-aarch64.xz"));

/// The modules, packed as xz, in the order of [`KMIS`].
const MODULES: [&[u8]; 3] = [
    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../resources/lkm/lkm-aarch64-android15-6.6_kernelsu.ko.xz")),
    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../resources/lkm/lkm-aarch64-android16-6.12_kernelsu.ko.xz")),
    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../resources/lkm/lkm-aarch64-android17-6.18_kernelsu.ko.xz")),
];

/// The name the module lies under at the root of the ramdisk, which the
/// wrapper loads.
pub const MODULE: &str = "kernelsu.ko";

/// What the kernel runs at the first start, and what the image held of it.
const INIT: &str = "init";
const REAL_INIT: &str = "init.real";

/// The file bits of a regular file, which an entry's mode starts with.
const S_IFREG: u32 = 0o100000;

/// The KMI among [`KMIS`] that a kernel names: its release line, or the
/// Android that built it, as `/proc/version` writes them.
pub fn kmi_of(kernel: &str) -> Option<&'static str> {
    if let Some(found) = KMIS.iter().copied().find(|kmi| kernel.contains(kmi)) {
        return Some(found);
    }
    if let Some(found) = KMIS
        .iter()
        .zip(ANDROIDS)
        .find(|(_, android)| kernel.contains(android))
        .map(|(kmi, _)| *kmi)
    {
        return Some(found);
    }
    let release = kernel.split(['-', ' ']).next().unwrap_or(kernel);
    KMIS.iter().copied().find(|kmi| {
        let version = kmi.split_once('-').map(|(_, version)| version).unwrap_or("");
        release == version || release.starts_with(&format!("{version}."))
    })
}

/// The wrapper, unpacked.
pub fn wrapper() -> Result<Vec<u8>> {
    unpack(KSUINIT)
}

/// The module built for `kmi`, unpacked.
pub fn module(kmi: &str) -> Result<Vec<u8>> {
    let at = KMIS.iter().position(|k| *k == kmi).ok_or_else(|| anyhow!("{kmi} is not a KMI this build carries, of {KMIS:?}"))?;
    unpack(MODULES[at])
}

fn unpack(packed: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    lzma_rs::xz_decompress(&mut Cursor::new(packed), &mut out).map_err(|e| anyhow!("unpack: {e:?}"))?;
    Ok(out)
}

/// Whether the ramdisk already carries what [`patch_ramdisk`] would put in
/// it: the image was patched before, and patching it again would leave the
/// wrapper calling itself.
pub fn patched(ramdisk: &Ramdisk) -> bool {
    ramdisk.find(REAL_INIT).is_some() && ramdisk.find(MODULE).is_some()
}

/// KernelSU into the ramdisk: `init` renamed to [`REAL_INIT`], the wrapper
/// as `init`, and the module for `kmi` beside them both.
pub fn patch_ramdisk(ramdisk: &mut Ramdisk, kmi: &str) -> Result<()> {
    let init = ramdisk.find(INIT).context("the ramdisk holds no init")?;
    ensure!(!init.is_dir(), "the ramdisk's init is a folder");
    ensure!(ramdisk.find(REAL_INIT).is_none(), "the ramdisk holds {} already", REAL_INIT);
    ensure!(ramdisk.find(MODULE).is_none(), "the ramdisk holds {} already", MODULE);
    let module = module(kmi)?;
    let wrapper = wrapper()?;
    rename(ramdisk, INIT, REAL_INIT)?;
    set(ramdisk, INIT, 0o755, wrapper)?;
    set(ramdisk, MODULE, 0o644, module)?;
    Ok(())
}

/// KernelSU into the boot or init_boot image `image`: the image as it is
/// with its ramdisk patched, everything else as it was.
pub fn patch(image: &[u8], kmi: &str) -> Result<Vec<u8>> {
    let mut boot = BootImage::parse(image).context("read the image")?;
    let mut ramdisk = Ramdisk::decode(&boot.ramdisk).context("open the ramdisk, which is compressed as an Android ramdisk is")?;
    patch_ramdisk(&mut ramdisk, kmi)?;
    boot.ramdisk = ramdisk.encode().context("pack the ramdisk")?;
    boot.to_bytes().context("write the image")
}

/// Whether the image carries the wrapper: its ramdisk holds what
/// [`patch_ramdisk`] puts there.
pub fn is_patched(image: &[u8]) -> Result<bool> {
    let boot = BootImage::parse(image).context("read the image")?;
    let ramdisk = Ramdisk::decode(&boot.ramdisk).context("open the ramdisk")?;
    Ok(patched(&ramdisk))
}

fn rename(ramdisk: &mut Ramdisk, from: &str, to: &str) -> Result<()> {
    ensure!(ramdisk.find(to).is_none(), "{to} is in the ramdisk already");
    let entry = ramdisk.entries.iter_mut().find(|e| e.name == from).ok_or_else(|| anyhow!("{from} is not in the ramdisk"))?;
    entry.name = to.to_owned();
    Ok(())
}

/// Replace the entry `name`, or add it where there is none.
fn set(ramdisk: &mut Ramdisk, name: &str, mode: u32, data: Vec<u8>) -> Result<()> {
    match ramdisk.entries.iter_mut().find(|e| e.name == name) {
        Some(entry) => {
            entry.mode = S_IFREG | mode;
            entry.data = data;
            Ok(())
        }
        None => ramdisk.add(name, mode, data),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramdisk() -> Ramdisk {
        let mut ramdisk = Ramdisk { entries: Vec::new() };
        ramdisk.add("init", 0o750, b"the system's own init".to_vec()).unwrap();
        ramdisk.add("system/bin/sh", 0o755, b"sh".to_vec()).unwrap();
        ramdisk
    }

    fn arch(bytes: &[u8]) -> u16 {
        u16::from_le_bytes([bytes[18], bytes[19]])
    }

    #[test]
    fn the_modules_and_the_wrapper_are_arm64_programs() {
        let wrapper = wrapper().unwrap();
        assert_eq!(arch(&wrapper), 0xb7, "aarch64's own machine number");
        for kmi in KMIS {
            let module = module(kmi).unwrap();
            assert_eq!(arch(&module), 0xb7, "{kmi}");
        }
        assert!(module("android14-6.1").is_err());
    }

    #[test]
    fn patching_puts_the_wrapper_in_inits_place_and_the_module_beside_it() {
        let mut ramdisk = ramdisk();
        assert!(!patched(&ramdisk));
        patch_ramdisk(&mut ramdisk, "android15-6.6").unwrap();
        assert!(patched(&ramdisk));
        let real = ramdisk.find(REAL_INIT).unwrap();
        assert_eq!(real.data, b"the system's own init");
        assert_eq!(real.mode & 0o777, 0o750);
        let init = ramdisk.find(INIT).unwrap();
        assert_eq!(arch(&init.data), 0xb7);
        assert_eq!(init.mode & 0o777, 0o755);
        let module = ramdisk.find(MODULE).unwrap();
        assert_eq!(arch(&module.data), 0xb7);
        assert_eq!(ramdisk.find("system/bin/sh").unwrap().data, b"sh");
    }

    #[test]
    fn an_image_is_not_patched_twice() {
        let mut ramdisk = ramdisk();
        patch_ramdisk(&mut ramdisk, "android17-6.18").unwrap();
        assert!(patch_ramdisk(&mut ramdisk, "android17-6.18").is_err());
    }

    #[test]
    fn a_ramdisk_without_an_init_is_refused() {
        let mut ramdisk = Ramdisk { entries: Vec::new() };
        assert!(patch_ramdisk(&mut ramdisk, "android16-6.12").is_err());
    }

    #[test]
    fn the_kernel_names_the_kmi_it_is_built_for() {
        assert_eq!(kmi_of("6.6.118-android15-8-g9bc34d5b0c79"), Some("android15-6.6"));
        assert_eq!(kmi_of("6.12.30-android16-12-gabc"), Some("android16-6.12"));
        assert_eq!(kmi_of("6.18.2-android17-3-gdef"), Some("android17-6.18"));
        assert_eq!(kmi_of("6.6.30"), Some("android15-6.6"));
        assert_eq!(kmi_of("6.12.1"), Some("android16-6.12"));
        assert_eq!(kmi_of("android16-6.12"), Some("android16-6.12"));
        assert_eq!(kmi_of("5.15.94-android13-8"), None);
    }
}
