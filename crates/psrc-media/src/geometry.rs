//! 原生视频处理器使用的裁剪和目标矩形，尺寸均为物理像素。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

pub fn video_rects(source: (u32, u32), target: (u32, u32), aspect: u32) -> (Rect, Rect) {
    let (sw, sh) = (source.0.max(1) as f64, source.1.max(1) as f64);
    let (tw, th) = (target.0.max(1) as f64, target.1.max(1) as f64);
    let rect = |w: f64, h: f64, cw: f64, ch: f64| Rect {
        left: ((cw - w) / 2.).round() as i32,
        top: ((ch - h) / 2.).round() as i32,
        right: ((cw + w) / 2.).round() as i32,
        bottom: ((ch + h) / 2.).round() as i32,
    };
    let full_source = rect(sw, sh, sw, sh);
    let full_target = rect(tw, th, tw, th);
    match aspect {
        2 => (full_source, full_target),
        1 | 3 => {
            let scale = (tw / sw).max(th / sh) * if aspect == 3 { 1.1 } else { 1. };
            (rect(tw / scale, th / scale, sw, sh), full_target)
        }
        _ => {
            let scale = (tw / sw).min(th / sh);
            (full_source, rect(sw * scale, sh * scale, tw, th))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fit_letterboxes_and_fill_crops_within_source() {
        let (src, dst) = video_rects((1920, 1080), (1000, 1000), 0);
        assert_eq!(
            src,
            Rect {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080
            }
        );
        assert_eq!(dst.left, 0);
        assert_eq!(dst.right, 1000);
        assert!(dst.top > 200 && dst.bottom < 800);
        let (src, dst) = video_rects((1920, 1080), (1000, 1000), 1);
        assert_eq!(
            src,
            Rect {
                left: 420,
                top: 0,
                right: 1500,
                bottom: 1080
            }
        );
        assert_eq!(
            dst,
            Rect {
                left: 0,
                top: 0,
                right: 1000,
                bottom: 1000
            }
        );
        let (zoom, _) = video_rects((1920, 1080), (1000, 1000), 3);
        assert!(zoom.left > src.left && zoom.top > 0);
    }
}
