//! Recording fake for `Win32Ops`. Only mutations, child enumeration and sleeps
//! are recorded, so tests can compare whole call sequences.

use super::win32::*;
use crate::backend::Hwnd;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    time::Duration,
};

pub const PROGMAN: Hwnd = Hwnd(10);
pub const DEF_VIEW: Hwnd = Hwnd(20);
pub const WORKER_W: Hwnd = Hwnd(30);
pub const OTHER: Hwnd = Hwnd(40);
pub const HOST: Hwnd = Hwnd(50);
pub const SURFACE: Hwnd = Hwnd(100);

#[derive(Debug, Clone, PartialEq)]
pub enum Call {
    Message(Hwnd, u32, usize, isize, u32),
    SetLong(Hwnd, i32, u32),
    Layered(Hwnd, u32, u8, u32),
    SetParent(Hwnd, Hwnd),
    Pos(Hwnd, HwndInsertAfter, [i32; 4], u32),
    EnumChildren(Hwnd),
    Sleep(u64),
}

#[derive(Default)]
pub struct MockWin32 {
    pub progman: Option<Hwnd>,
    /// Number of initial `find_progman` calls that return nothing.
    pub progman_misses: Cell<u32>,
    pub top_level: Vec<Hwnd>,
    /// (parent, after, class) -> result
    pub windows: HashMap<(Option<Hwnd>, Option<Hwnd>, &'static str), Hwnd>,
    pub descendants: Vec<Hwnd>,
    pub longs: RefCell<HashMap<(Hwnd, i32), i32>>,
    pub fail_read_ex_style: bool,
    pub fail_set_long: Option<i32>,
    pub fail_layered: bool,
    pub fail_set_parent: bool,
    pub fail_pos_of: Option<Hwnd>,
    pub explorer_pid: Cell<Option<u32>>,
    pub calls: RefCell<Vec<Call>>,
}

impl MockWin32 {
    /// Non-raised tree: a top-level host holds DefView; WorkerW follows it.
    pub fn classic() -> Self {
        let mut m = Self {
            progman: Some(PROGMAN),
            top_level: vec![HOST, WORKER_W, PROGMAN],
            ..Self::default()
        };
        m.windows
            .insert((Some(HOST), None, "SHELLDLL_DefView"), DEF_VIEW);
        m.windows.insert((None, Some(HOST), "WorkerW"), WORKER_W);
        m
    }

    /// Raised tree: DefView and WorkerW are both children of Progman.
    pub fn raised() -> Self {
        let mut m = Self {
            progman: Some(PROGMAN),
            top_level: vec![PROGMAN],
            descendants: vec![DEF_VIEW, WORKER_W],
            ..Self::default()
        };
        m.longs
            .borrow_mut()
            .insert((PROGMAN, GWL_EXSTYLE), WS_EX_NOREDIRECTIONBITMAP as i32);
        m.windows
            .insert((Some(PROGMAN), None, "SHELLDLL_DefView"), DEF_VIEW);
        m.windows.insert((Some(PROGMAN), None, "WorkerW"), WORKER_W);
        m
    }

    pub fn calls(&self) -> Vec<Call> {
        self.calls.borrow().clone()
    }

    fn record(&self, call: Call) {
        self.calls.borrow_mut().push(call);
    }
}

impl Win32Ops for MockWin32 {
    fn find_progman(&self) -> Option<Hwnd> {
        let misses = self.progman_misses.get();
        if misses > 0 {
            self.progman_misses.set(misses - 1);
            return None;
        }
        self.progman
    }
    fn send_message_timeout(&self, h: Hwnd, msg: u32, w: usize, l: isize, t: u32) {
        self.record(Call::Message(h, msg, w, l, t));
    }
    fn enum_top_level_windows(&self) -> Vec<Hwnd> {
        self.top_level.clone()
    }
    fn find_window_ex(
        &self,
        parent: Option<Hwnd>,
        after: Option<Hwnd>,
        class: &str,
        _title: Option<&str>,
    ) -> Option<Hwnd> {
        self.windows
            .iter()
            .find(|((p, a, c), _)| *p == parent && *a == after && *c == class)
            .map(|(_, h)| *h)
    }
    fn enum_child_windows(&self, parent: Hwnd) -> Vec<Hwnd> {
        self.record(Call::EnumChildren(parent));
        self.descendants.clone()
    }
    fn set_parent(&self, child: Hwnd, parent: Hwnd) -> Option<Hwnd> {
        self.record(Call::SetParent(child, parent));
        (!self.fail_set_parent).then_some(Hwnd(1))
    }
    fn set_window_pos(
        &self,
        h: Hwnd,
        after: HwndInsertAfter,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        flags: u32,
    ) -> bool {
        self.record(Call::Pos(h, after, [x, y, cx, cy], flags));
        self.fail_pos_of != Some(h)
    }
    fn set_window_long(&self, h: Hwnd, index: i32, value: i32) -> Option<i32> {
        self.record(Call::SetLong(h, index, value as u32));
        if self.fail_set_long == Some(index) {
            return None;
        }
        Some(
            self.longs
                .borrow_mut()
                .insert((h, index), value)
                .unwrap_or(0),
        )
    }
    fn get_window_long(&self, h: Hwnd, index: i32) -> Option<i32> {
        if index == GWL_EXSTYLE && self.fail_read_ex_style {
            return None;
        }
        Some(*self.longs.borrow().get(&(h, index)).unwrap_or(&0))
    }
    fn set_layered_window_attributes(&self, h: Hwnd, key: u32, alpha: u8, flags: u32) -> bool {
        self.record(Call::Layered(h, key, alpha, flags));
        !self.fail_layered
    }
    fn get_explorer_pid(&self) -> Option<u32> {
        self.explorer_pid.get()
    }
    fn sleep(&self, d: Duration) {
        self.record(Call::Sleep(d.as_millis() as u64));
    }
}
