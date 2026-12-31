//! A custom test harness, never a release binary. Reuse the real UI and its
//! cfg(test) substitutes without linking the automation bridge into DeskTwill.
#![allow(dead_code, unused_imports)] // No libtest runner for the shared unit tests.

#[path = "../src"]
mod shared {
    pub(crate) mod annotation;
    pub(crate) mod border;
    pub(crate) mod capture;
    pub(crate) mod clipboard;
    pub(crate) mod demo;
    pub(crate) mod fonts;
    pub(crate) mod frame;
    pub(crate) mod geometry;
    pub(crate) mod mic;
    pub(crate) mod native;
    pub(crate) mod ocr;
    pub(crate) mod output;
    pub(crate) mod scroll;
    pub(crate) mod selection;
    pub(crate) mod store;
    pub(crate) mod video;
    pub(crate) mod viewer;
}
use shared::*;

#[path = "../src/hotkey.rs"]
mod hotkey;

mod ui {
    include!("../src/ui/mod.rs");

    pub fn run_fixture(data_dir: std::path::PathBuf) {
        launch(
            Services {
                capture: sample::scene,
                recover: |_, _| anyhow::bail!("No real windows in the fixture"),
                publish: |_, _, _| Ok(Some("测试完成，未写入剪贴板或文件")),
                on_window: super::attach,
            },
            Some(data_dir),
        );
    }
}

use anyhow::{Result, ensure};
use gpui_mcp::{
    AppId, ApplicationCommandDescriptor, ApplicationCommandRequest, ApplicationCommandResponse,
    ApplicationCommandResult, BridgeConfig, BridgeError, BridgeHandle, ErrorCode,
};
use serde_json::json;
use windows_sys::Win32::System::{StationsAndDesktops::*, Threading::GetCurrentThreadId};

fn name(desktop: HDESK) -> Result<String> {
    let mut buf = [0u16; 256];
    let mut bytes = 0;
    ensure!(!desktop.is_null(), "Cannot access desktop");
    let ok = unsafe {
        GetUserObjectInformationW(
            desktop,
            UOI_NAME,
            buf.as_mut_ptr().cast(),
            size_of_val(&buf) as u32,
            &mut bytes,
        )
    };
    ensure!(ok != 0 && bytes >= 2, "Cannot verify desktop");
    Ok(String::from_utf16(&buf[..bytes as usize / 2 - 1])?)
}

fn verify() -> Result<()> {
    let expected = std::env::var("DESKTWILL_TEST_DESKTOP")?;
    let current = name(unsafe { GetThreadDesktop(GetCurrentThreadId()) })?;
    ensure!(
        current.starts_with("DeskTwill-Test-") && current == expected,
        "Wrong test desktop"
    );
    let input = unsafe { OpenInputDesktop(0, 0, DESKTOP_READOBJECTS) };
    ensure!(!input.is_null(), "Cannot verify input desktop");
    let active = name(input);
    unsafe { CloseDesktop(input) };
    ensure!(active? != current, "Refusing the input desktop");
    Ok(())
}

// WGC can return 0x0 for every HWND on a non-input desktop. Render only the
// selected window's GPUI scene. Never fall back to a desktop capture.
fn preview(window: &gpui::Window, role: &str) -> Result<serde_json::Value> {
    verify()?;
    let dir = std::env::var("DESKTWILL_MCP_ARTIFACTS")?;
    let image = window.render_to_image()?;
    let mut file = tempfile::Builder::new()
        .prefix(role)
        .suffix(".png")
        .tempfile_in(dir)?;
    image.write_to(&mut file, image::ImageFormat::Png)?;
    let (_, path) = file.keep()?;
    Ok(json!({ "path": path, "width": image.width(), "height": image.height() }))
}

fn attach(window: &mut gpui::Window, cx: &gpui::App, role: &'static str) -> Box<dyn std::any::Any> {
    verify().expect("isolated window");
    let owner = unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(
            native::hwnd(window),
            std::ptr::null_mut(),
        )
    };
    assert_eq!(
        owner,
        unsafe { GetCurrentThreadId() },
        "unexpected HWND owner"
    );
    let config = BridgeConfig::new(AppId::new("desktwill").unwrap(), role)
        .endpoint_dir(std::env::var_os("DESKTWILL_MCP_DIR").unwrap())
        .unwrap();
    let bridge = BridgeHandle::install(window, cx, config).expect("install gpui-mcp");
    bridge.on_command(move |request, window, _| {
        const PREVIEW: &str = "render_preview";
        match request {
            ApplicationCommandRequest::List => Ok(ApplicationCommandResponse::List(vec![
                ApplicationCommandDescriptor {
                    name: PREVIEW.into(),
                    title: "Render DeskTwill preview".into(),
                    description: "Save this GPUI scene as a local PNG without desktop capture. Returns path, width and height.".into(),
                    input_schema: json!({"type": "object", "additionalProperties": false}),
                    mutating: true,
                },
            ])),
            ApplicationCommandRequest::Execute { name, arguments }
                if name == PREVIEW && arguments == json!({}) =>
            {
                let output = preview(window, role)
                    .map_err(|e| BridgeError::new(ErrorCode::Internal, e.to_string()))?;
                Ok(ApplicationCommandResponse::Result(ApplicationCommandResult {
                    name, revision: None, output,
                }))
            }
            _ => Err(BridgeError::new(ErrorCode::InvalidRequest, "Expected render_preview with {}")),
        }
    }).expect("register preview");
    // Opening a child hides its parent before the MCP click settles. Windows
    // stops sending WM_PAINT then. Finish dirty frames without presenting them.
    let pump = window.spawn(cx, async move |cx| {
        loop {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(100))
                .await;
            let result = cx.update(|window, cx| {
                if !window.is_visible() && window.frame_pending() {
                    window.draw(cx).clear(cx);
                }
            });
            if result.is_err() {
                break;
            }
        }
    });
    Box::new((bridge, pump))
}

fn main() -> Result<()> {
    verify()?;
    let dir = std::path::PathBuf::from(std::env::var("DESKTWILL_MCP_DIR")?);
    ensure!(
        dir.is_absolute() && dir.is_dir(),
        "Missing session directory"
    );
    ui::run_fixture(dir);
    Ok(())
}
