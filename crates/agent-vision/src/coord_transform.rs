use agent_types::LogicalPoint;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MonitorGeometry {
    pub logical_x: i32,
    pub logical_y: i32,
    pub logical_width: u32,
    pub logical_height: u32,
    pub physical_width: u32,
    pub physical_height: u32,
    pub scale_factor: f64,
}

#[must_use]
pub fn frame_to_logical(frame_x: u32, frame_y: u32, monitor: &MonitorGeometry) -> LogicalPoint {
    let scale_x = if monitor.logical_width > 0 && monitor.physical_width > 0 {
        f64::from(monitor.logical_width) / f64::from(monitor.physical_width)
    } else if monitor.scale_factor > 0.0 {
        1.0 / monitor.scale_factor
    } else {
        1.0
    };

    let scale_y = if monitor.logical_height > 0 && monitor.physical_height > 0 {
        f64::from(monitor.logical_height) / f64::from(monitor.physical_height)
    } else if monitor.scale_factor > 0.0 {
        1.0 / monitor.scale_factor
    } else {
        1.0
    };

    let rel_x = (f64::from(frame_x) * scale_x).round() as i32;
    let rel_y = (f64::from(frame_y) * scale_y).round() as i32;

    let max_rel_x = i32::try_from(monitor.logical_width.saturating_sub(1)).unwrap_or(i32::MAX);
    let max_rel_y = i32::try_from(monitor.logical_height.saturating_sub(1)).unwrap_or(i32::MAX);

    LogicalPoint {
        x: monitor.logical_x.saturating_add(rel_x.clamp(0, max_rel_x)),
        y: monitor.logical_y.saturating_add(rel_y.clamp(0, max_rel_y)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_100_and_125_fractional_scaling_and_multi_monitor_offset() {
        let primary_100 = MonitorGeometry {
            logical_x: 0,
            logical_y: 0,
            logical_width: 1920,
            logical_height: 1200,
            physical_width: 1920,
            physical_height: 1200,
            scale_factor: 1.0,
        };
        assert_eq!(
            frame_to_logical(960, 600, &primary_100),
            LogicalPoint { x: 960, y: 600 }
        );

        // 1920x1200 physical at 125% GNOME fractional scale => 1536x960 logical
        let laptop_125 = MonitorGeometry {
            logical_x: 0,
            logical_y: 0,
            logical_width: 1536,
            logical_height: 960,
            physical_width: 1920,
            physical_height: 1200,
            scale_factor: 1.25,
        };
        assert_eq!(
            frame_to_logical(1250, 750, &laptop_125),
            LogicalPoint { x: 1000, y: 600 }
        );

        let secondary = MonitorGeometry {
            logical_x: 1536,
            logical_y: 0,
            logical_width: 1920,
            logical_height: 1080,
            physical_width: 1920,
            physical_height: 1080,
            scale_factor: 1.0,
        };
        assert_eq!(
            frame_to_logical(100, 200, &secondary),
            LogicalPoint { x: 1636, y: 200 }
        );
    }
}
