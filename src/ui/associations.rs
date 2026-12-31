//! Windows per-user "Open with" registration. Only advertise a handler when
//! explicitly requested. Windows owns the choice of defaults for each extension.
use super::desktop;
use crate::viewer::edit::Format;
use anyhow::{Context, Result, ensure};
use std::{
    ffi::{OsStr, OsString},
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::HWND,
        UI::{Controls::Dialogs::*, Shell::*, WindowsAndMessaging::SW_SHOWNORMAL},
    },
    w,
};
use winreg::{RegKey, enums::HKEY_CURRENT_USER};

pub(super) struct Handler {
    prog_id: &'static str,
    label: &'static str,
    flag: &'static str,
    extensions: &'static [&'static str],
    optional: &'static [&'static str],
}

pub(super) const IMAGES: Handler = Handler {
    prog_id: "DeskTwill.Image",
    label: "DeskTwill 图片工具",
    flag: "--image",
    extensions: crate::viewer::EXTENSIONS,
    optional: crate::viewer::OPTIONAL,
};

const CAPABILITIES: &str = r"Software\DeskTwill\Capabilities";
const REGISTERED: &str = r"Software\RegisteredApplications";

impl Handler {
    fn registration(&self, exe: &Path, codecs: &[String]) -> Result<Vec<(String, String, String)>> {
        let exe = exe.to_str().context("程序路径无效。")?;
        let icon = format!(r#""{exe}",0"#);
        let class = format!(r"Software\Classes\{}", self.prog_id);
        let mut values = vec![
            (class.clone(), String::new(), self.label.into()),
            (format!(r"{class}\DefaultIcon"), String::new(), icon.clone()),
            (
                format!(r"{class}\shell\open\command"),
                String::new(),
                format!(r#""{exe}" {} "%1""#, self.flag),
            ),
            (
                CAPABILITIES.into(),
                "ApplicationName".into(),
                "DeskTwill".into(),
            ),
            (CAPABILITIES.into(), "ApplicationIcon".into(), icon),
            (
                CAPABILITIES.into(),
                "ApplicationDescription".into(),
                "DeskTwill 桌面工具".into(),
            ),
        ];
        for ext in self.extensions.iter().chain(
            self.optional
                .iter()
                .filter(|&&ext| codecs.iter().any(|e| e == ext)),
        ) {
            values.push((
                format!(r"{CAPABILITIES}\FileAssociations"),
                format!(".{ext}"),
                self.prog_id.into(),
            ));
        }
        values.push((REGISTERED.into(), "DeskTwill".into(), CAPABILITIES.into()));
        Ok(values)
    }

    pub(super) fn configure(&self) -> Result<(usize, bool)> {
        ensure!(
            !desktop::isolated() && super::inspection_dir().is_none(),
            "测试环境不修改默认应用。"
        );
        // A failed query must not prevent built-in registration or retire
        // optional entries whose current support could not be established.
        let detected = crate::viewer::decoder_extensions().ok();
        let codecs = detected.as_deref().unwrap_or_default();
        let entries = self.registration(&std::env::current_exe()?, codecs)?;
        let count = entries
            .iter()
            .filter(|(_, name, _)| name.starts_with('.'))
            .count();
        let root = RegKey::predef(HKEY_CURRENT_USER);
        for (key, name, value) in entries {
            root.create_subkey(key)?.0.set_value(name, &value)?;
        }
        // Retire only our own optional capabilities after a codec is removed.
        let types = root
            .create_subkey(format!(r"{CAPABILITIES}\FileAssociations"))?
            .0;
        for &ext in self.optional {
            let name = format!(".{ext}");
            if detected.is_some()
                && !codecs.iter().any(|e| e == ext)
                && types
                    .get_value::<String, _>(&name)
                    .is_ok_and(|v| v == self.prog_id)
            {
                types.delete_value(name)?;
            }
        }
        unsafe {
            SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, null(), null());
            let open = |uri| {
                ShellExecuteW(null_mut(), w!("open"), uri, null(), null(), SW_SHOWNORMAL) as usize
                    > 32
            };
            ensure!(
                open(w!("ms-settings:defaultapps?registeredAppUser=DeskTwill"))
                    || open(w!("ms-settings:defaultapps")),
                "请手动打开 Windows「设置 → 应用 → 默认应用」，搜索 DeskTwill。"
            );
        }
        Ok((count, detected.is_some()))
    }

    // A native modal loop dispatches owner messages before returning. Never run
    // that loop inside a GPUI update or on the shared decoder (MTA) pool.
    pub(super) async fn pick(
        &'static self,
        owner: HWND,
        save_copy_of: Option<(PathBuf, Format)>,
    ) -> Result<Option<PathBuf>> {
        #[cfg(not(test))]
        ensure!(!desktop::isolated(), "测试环境不打开系统文件窗口。");
        #[cfg(test)]
        ensure!(
            desktop::test_desktop() == Some(true),
            "文件窗口测试需要隔离桌面。"
        );
        let (send, receive) = async_channel::bounded(1);
        let owner = owner as usize;
        std::thread::Builder::new()
            .name("image-picker".into())
            .spawn(move || {
                let _ = send.send_blocking(self.pick_on_thread(
                    owner as HWND,
                    save_copy_of.as_ref().map(|(p, f)| (p.as_path(), *f)),
                ));
            })
            .context("无法启动文件选择窗口。")?;
        receive.recv().await.context("文件选择窗口已意外关闭。")?
    }

    fn pick_on_thread(
        &self,
        owner: HWND,
        save_copy_of: Option<(&Path, Format)>,
    ) -> Result<Option<PathBuf>> {
        use windows::Win32::System::Com::{
            COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize,
        };

        struct Apartment;
        impl Drop for Apartment {
            fn drop(&mut self) {
                unsafe { CoUninitialize() }
            }
        }
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
            .ok()
            .context("无法初始化文件选择窗口。")?;
        let _apartment = Apartment;
        #[cfg(test)]
        let dir: Vec<u16> = concat!(env!("CARGO_MANIFEST_DIR"), "\\docs\0")
            .encode_utf16()
            .collect();
        let filter = self
            .extensions
            .iter()
            .chain(self.optional)
            .map(|e| format!("*.{e}"))
            .collect::<Vec<_>>()
            .join(";");
        let filter: Vec<_> = format!("图片文件\0{filter}\0所有文件\0*.*\0\0")
            .encode_utf16()
            .collect();
        let mut path = vec![0u16; 32768];
        let mut dialog = OPENFILENAMEW {
            lStructSize: size_of::<OPENFILENAMEW>() as u32,
            hwndOwner: owner,
            lpstrTitle: w!("打开图片"),
            #[cfg(test)]
            lpstrInitialDir: dir.as_ptr(),
            lpstrFilter: filter.as_ptr(),
            nFilterIndex: 1,
            lpstrFile: path.as_mut_ptr(),
            nMaxFile: path.len() as u32,
            Flags: OFN_EXPLORER
                | OFN_FILEMUSTEXIST
                | OFN_PATHMUSTEXIST
                | OFN_NOCHANGEDIR
                | OFN_DONTADDTORECENT,
            ..Default::default()
        };
        let accepted = if let Some((source, format)) = save_copy_of {
            let mut name = source.file_stem().context("无效文件名。")?.to_owned();
            name.push(format!(" - 副本.{}", format.extension()));
            let proposed: Vec<_> = source
                .with_file_name(name)
                .as_os_str()
                .encode_wide()
                .collect();
            ensure!(
                proposed.len() < path.len(),
                "副本路径过长，请缩短原文件名。"
            );
            path[..proposed.len()].copy_from_slice(&proposed);
            dialog.lpstrTitle = w!("保存图片副本");
            let ext = format.extension();
            let filter = format!("{} 图片 (*.{ext})\0*.{ext}\0\0", format.name())
                .encode_utf16()
                .collect::<Vec<_>>();
            let default_ext = ext.encode_utf16().chain([0]).collect::<Vec<_>>();
            dialog.lpstrFilter = filter.as_ptr();
            dialog.lpstrDefExt = default_ext.as_ptr();
            dialog.Flags &= !OFN_FILEMUSTEXIST;
            unsafe { GetSaveFileNameW(&mut dialog) }
        } else {
            unsafe { GetOpenFileNameW(&mut dialog) }
        };
        if accepted == 0 {
            let code = unsafe { CommDlgExtendedError() };
            ensure!(code == 0, "无法打开文件窗口（{code}）。");
            return Ok(None);
        }
        let len = path
            .iter()
            .position(|v| *v == 0)
            .context("无效文件路径。")?;
        Ok(Some(OsString::from_wide(&path[..len]).into()))
    }

    pub(super) fn argument(&self, mut args: impl Iterator<Item = OsString>) -> Option<PathBuf> {
        let first = args.next()?;
        let path = if first == self.flag {
            args.next()?
        } else {
            first
        };
        let path = PathBuf::from(path);
        if !self.accepts(&path) || args.next().is_some() {
            return None;
        }
        std::path::absolute(path).ok()
    }

    pub(super) fn accepts(&self, path: &Path) -> bool {
        path.extension().and_then(OsStr::to_str).is_some_and(|ext| {
            self.extensions
                .iter()
                .chain(self.optional)
                .any(|e| e.eq_ignore_ascii_case(ext))
        }) && !path.as_os_str().encode_wide().any(|c| c == 0)
    }
}

#[test]
fn registration_advertises_only_supported_types_and_never_sets_defaults() -> Result<()> {
    let plan = IMAGES.registration(
        Path::new(r"C:\工具 箱\DeskTwill.exe"),
        &["cr2".into(), "cr2".into(), "exe".into()],
    )?;
    assert_eq!(plan[2].2, r#""C:\工具 箱\DeskTwill.exe" --image "%1""#);
    for ext in IMAGES.extensions.iter().chain(["cr2"].iter()) {
        assert_eq!(
            plan.iter()
                .filter(|(_, name, value)| name == &format!(".{ext}") && value == IMAGES.prog_id)
                .count(),
            1
        );
    }
    assert!(
        !plan
            .iter()
            .any(|(_, name, _)| name == ".exe" || name == ".jxl")
    );
    assert!(plan.iter().all(|(k, _, _)| k == REGISTERED
        || k.starts_with(CAPABILITIES)
        || k.starts_with(r"Software\Classes\DeskTwill.")));
    let path = r"C:\相册 (1)\夜 色.JPG";
    for args in [vec!["--image", path], vec![path]] {
        assert_eq!(
            IMAGES.argument(args.into_iter().map(Into::into)),
            Some(path.into())
        );
    }
    for args in [
        vec!["--startup"],
        vec!["--image"],
        vec!["C:\\a.exe"],
        vec![path, "--startup"],
    ] {
        assert!(IMAGES.argument(args.into_iter().map(Into::into)).is_none());
    }
    assert!(IMAGES.configure().is_err());
    Ok(())
}
