//! 다른 앱 창이 디스플레이를 얼마나 덮는지 계산한다.
//!
//! 바탕화면 레벨 창은 AppKit `occlusionState`가 항상 "안 보임"이라 쓸 수 없다(M1에서 확인).
//! 그래서 화면에 떠 있는 창 목록을 주기적으로 읽어 덮인 비율을 직접 잰다.

use std::collections::HashMap;

use backlit_platform::DisplayId;
use objc2::rc::Retained;
use objc2_core_foundation::CGRect;
use objc2_core_graphics::{
    CGDisplayBounds, CGWindowListCopyWindowInfo, CGWindowListOption, kCGNullWindowID,
};
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString, ns_string};

/// 이 비율 이상 덮이면 가려졌다고 본다. 최대화 창은 메뉴 막대와 Dock 자리를 남기므로 1.0보다 낮게 둔다.
pub(crate) const OCCLUDED_AT: f64 = 0.9;

/// 축에 평행한 사각형. 전역 좌표(주 디스플레이 왼쪽 위가 원점, 아래로 +y).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl From<CGRect> for Rect {
    fn from(r: CGRect) -> Self {
        Self {
            x: r.origin.x,
            y: r.origin.y,
            w: r.size.width,
            h: r.size.height,
        }
    }
}

impl Rect {
    fn contains(&self, px: f64, py: f64) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
}

/// 격자 표본으로 `display` 중 `windows`가 덮는 비율을 0..=1로 낸다. 창이 겹쳐도 한 번만 센다.
pub(crate) fn covered_fraction(display: Rect, windows: &[Rect]) -> f64 {
    const COLS: usize = 64;
    const ROWS: usize = 36;
    if display.w <= 0.0 || display.h <= 0.0 {
        return 0.0;
    }
    let mut hit = 0;
    for row in 0..ROWS {
        let py = display.y + (row as f64 + 0.5) * display.h / ROWS as f64;
        for col in 0..COLS {
            let px = display.x + (col as f64 + 0.5) * display.w / COLS as f64;
            if windows.iter().any(|w| w.contains(px, py)) {
                hit += 1;
            }
        }
    }
    hit as f64 / (COLS * ROWS) as f64
}

/// 화면에 보이는 다른 앱의 일반 창(레이어 0, 불투명도 > 0) 영역.
pub(crate) fn foreign_windows() -> Vec<Rect> {
    let options =
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
    let Some(list) = CGWindowListCopyWindowInfo(options, kCGNullWindowID) else {
        return Vec::new();
    };
    // SAFETY: CFArray와 NSArray는 무료 브리징된다. 항목은 CFDictionary(= NSDictionary)다.
    let list: Retained<NSArray<NSDictionary<NSString, objc2::runtime::AnyObject>>> = unsafe {
        Retained::retain(
            objc2_core_foundation::CFRetained::as_ptr(&list)
                .as_ptr()
                .cast(),
        )
    }
    .expect("CFArray 포인터는 null이 아니다");
    let me = std::process::id() as i64;
    let num = |d: &NSDictionary<NSString, objc2::runtime::AnyObject>, k: &NSString| {
        d.objectForKey(k)
            .and_then(|o| o.downcast::<NSNumber>().ok())
            .map(|n| n.doubleValue())
    };
    list.iter()
        .filter(|w| num(w, ns_string!("kCGWindowLayer")) == Some(0.0))
        .filter(|w| num(w, ns_string!("kCGWindowOwnerPID")) != Some(me as f64))
        .filter(|w| num(w, ns_string!("kCGWindowAlpha")).unwrap_or(1.0) > 0.0)
        .filter_map(|w| {
            let b = w
                .objectForKey(ns_string!("kCGWindowBounds"))?
                .downcast::<NSDictionary>()
                .ok()?;
            // SAFETY: kCGWindowBounds는 X·Y·Width·Height 숫자를 담은 사전이다.
            let b: Retained<NSDictionary<NSString, objc2::runtime::AnyObject>> =
                unsafe { Retained::cast_unchecked(b) };
            Some(Rect {
                x: num(&b, ns_string!("X"))?,
                y: num(&b, ns_string!("Y"))?,
                w: num(&b, ns_string!("Width"))?,
                h: num(&b, ns_string!("Height"))?,
            })
        })
        .collect()
}

/// 디스플레이의 전역 영역.
pub(crate) fn display_rect(id: DisplayId) -> Rect {
    CGDisplayBounds(id.0 as u32).into()
}

/// 디스플레이별 마지막 가림 상태. 바뀐 것만 돌려준다.
#[derive(Default)]
pub(crate) struct Tracker {
    last: HashMap<DisplayId, bool>,
}

impl Tracker {
    pub(crate) fn update(
        &mut self,
        displays: impl IntoIterator<Item = (DisplayId, Rect)>,
        windows: &[Rect],
    ) -> Vec<(DisplayId, bool)> {
        let mut changed = Vec::new();
        let mut seen = HashMap::new();
        for (id, rect) in displays {
            let occluded = covered_fraction(rect, windows) >= OCCLUDED_AT;
            // 처음 보는 디스플레이는 "보임"에서 시작한 것으로 본다(런타임의 초기값과 같다).
            if self.last.get(&id).copied().unwrap_or(false) != occluded {
                changed.push((id, occluded));
            }
            seen.insert(id, occluded);
        }
        self.last = seen;
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = Rect {
        x: 0.0,
        y: 0.0,
        w: 1920.0,
        h: 1080.0,
    };

    fn r(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect { x, y, w, h }
    }

    #[test]
    fn empty_and_full() {
        assert_eq!(covered_fraction(SCREEN, &[]), 0.0);
        assert_eq!(covered_fraction(SCREEN, &[SCREEN]), 1.0);
    }

    #[test]
    fn overlapping_windows_count_once() {
        let left = r(0.0, 0.0, 1200.0, 1080.0);
        let right = r(720.0, 0.0, 1200.0, 1080.0);
        assert_eq!(covered_fraction(SCREEN, &[left, right]), 1.0);
        let half = covered_fraction(SCREEN, &[r(0.0, 0.0, 960.0, 1080.0)]);
        assert!((half - 0.5).abs() < 0.02, "{half}");
    }

    #[test]
    fn maximized_window_counts_as_occluded() {
        // 메뉴 막대 25pt, Dock 70pt를 뺀 최대화 창.
        let maximized = r(0.0, 25.0, 1920.0, 1080.0 - 25.0 - 70.0);
        assert!(covered_fraction(SCREEN, &[maximized]) >= OCCLUDED_AT);
    }

    #[test]
    fn window_on_other_display_does_not_count() {
        let other = r(-1920.0, 0.0, 1920.0, 1080.0);
        assert_eq!(covered_fraction(SCREEN, &[other]), 0.0);
    }

    #[test]
    fn tracker_reports_only_changes() {
        let mut t = Tracker::default();
        let d = DisplayId(1);
        assert!(t.update([(d, SCREEN)], &[]).is_empty());
        assert_eq!(t.update([(d, SCREEN)], &[SCREEN]), vec![(d, true)]);
        assert!(t.update([(d, SCREEN)], &[SCREEN]).is_empty());
        assert_eq!(t.update([(d, SCREEN)], &[]), vec![(d, false)]);
    }
}
