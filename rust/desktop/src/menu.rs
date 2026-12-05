//! 최소 GTK 메뉴: 파일(PNG/CSV 내보내기·종료), 보기(새로고침·확대/축소), 도움말(정보).
//!
//! 메뉴 항목은 GTK 가속기(Ctrl+Shift+P 등)를 달아, X11 키 이벤트(XTEST)로 실제
//! 활성화할 수 있게 한다. 항목 활성화는 `AppEvent::Menu`로 메인 루프에 전달하고
//! `--export-on-ready`와 같은 내보내기 함수를 호출한다.
//!
//! 창 관리자가 없는 Xvfb에서도 메뉴는 GTK 위젯으로 그려지며, 키보드 가속기로
//! 항목 활성화 경로를 시험할 수 있다. 포인터로 팝업 메뉴를 여는 시험은 창 관리자
//! 좌표·포커스에 의존하므로 검증에서는 키보드 활성화를 쓴다.

use gtk::prelude::*;
use tao::event_loop::EventLoopProxy;
use tao::platform::unix::WindowExtUnix;

use crate::log;
use crate::AppEvent;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuAction {
    ExportPng,
    ExportCsv,
    Quit,
    Reload,
    ZoomIn,
    ZoomOut,
    About,
}

pub fn install(
    window: &tao::window::Window,
    proxy: EventLoopProxy<AppEvent>,
) -> Result<(), String> {
    let vbox = window
        .default_vbox()
        .ok_or_else(|| "메뉴를 붙일 기본 GTK 컨테이너가 없습니다".to_owned())?;
    let menubar = gtk::MenuBar::new();
    let accel = gtk::AccelGroup::new();
    window.gtk_window().add_accel_group(&accel);

    let file = submenu(&menubar, "파일(_F)");
    add_item(
        &file,
        "PNG 내보내기(_P)",
        Some("<Control><Shift>p"),
        &accel,
        &proxy,
        MenuAction::ExportPng,
    );
    add_item(
        &file,
        "CSV 내보내기(_C)",
        Some("<Control><Shift>c"),
        &accel,
        &proxy,
        MenuAction::ExportCsv,
    );
    file.append(&gtk::SeparatorMenuItem::new());
    add_item(
        &file,
        "종료(_Q)",
        Some("<Control>q"),
        &accel,
        &proxy,
        MenuAction::Quit,
    );

    let view = submenu(&menubar, "보기(_V)");
    add_item(
        &view,
        "새로고침(_R)",
        Some("<Control>r"),
        &accel,
        &proxy,
        MenuAction::Reload,
    );
    add_item(
        &view,
        "확대(_I)",
        Some("<Control>equal"),
        &accel,
        &proxy,
        MenuAction::ZoomIn,
    );
    add_item(
        &view,
        "축소(_O)",
        Some("<Control>minus"),
        &accel,
        &proxy,
        MenuAction::ZoomOut,
    );

    let help = submenu(&menubar, "도움말(_H)");
    add_item(
        &help,
        "정보(_A)",
        Some("F1"),
        &accel,
        &proxy,
        MenuAction::About,
    );

    vbox.pack_start(&menubar, false, false, 0);
    vbox.reorder_child(&menubar, 0);
    menubar.show_all();
    log::info("메뉴 설치: 파일/보기/도움말 (가속기 Ctrl+Shift+P, Ctrl+Shift+C, Ctrl+Q, Ctrl+R, Ctrl+equal, Ctrl+minus, F1)");
    Ok(())
}

fn submenu(bar: &gtk::MenuBar, label: &str) -> gtk::Menu {
    let item = gtk::MenuItem::with_mnemonic(label);
    let menu = gtk::Menu::new();
    item.set_submenu(Some(&menu));
    bar.append(&item);
    menu
}

fn add_item(
    menu: &gtk::Menu,
    label: &str,
    accelerator: Option<&str>,
    accel_group: &gtk::AccelGroup,
    proxy: &EventLoopProxy<AppEvent>,
    action: MenuAction,
) {
    let item = gtk::MenuItem::with_mnemonic(label);
    let sender = proxy.clone();
    item.connect_activate(move |_| {
        let _ = sender.send_event(AppEvent::Menu(action));
    });
    if let Some(text) = accelerator {
        match gtk::accelerator_parse_with_keycode(text) {
            Some((key, _codes, modifiers)) => {
                item.add_accelerator(
                    "activate",
                    accel_group,
                    key,
                    modifiers,
                    gtk::AccelFlags::VISIBLE,
                );
            }
            None => log::error(format!("메뉴 가속기를 해석하지 못했습니다: {text}")),
        }
    }
    menu.append(&item);
}
