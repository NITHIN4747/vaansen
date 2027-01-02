use agent_types::LogicalPoint;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferPx {
    pub x: u32,
    pub y: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MonitorLogical {
    pub x: i32,
    pub y: i32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PortalRemoteDesktopPoint {
    pub stream_node_id: u32,
    pub x: f64,
    pub y: f64,
}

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
pub fn buffer_to_monitor_logical(
    pt: BufferPx,
    monitor: &MonitorGeometry,
) -> Option<MonitorLogical> {
    if monitor.physical_width > 0
        && monitor.physical_height > 0
        && (pt.x >= monitor.physical_width || pt.y >= monitor.physical_height)
    {
        return None;
    }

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

    let rel_x = (f64::from(pt.x) * scale_x).round() as i32;
    let rel_y = (f64::from(pt.y) * scale_y).round() as i32;

    let max_rel_x = i32::try_from(monitor.logical_width.saturating_sub(1)).unwrap_or(i32::MAX);
    let max_rel_y = i32::try_from(monitor.logical_height.saturating_sub(1)).unwrap_or(i32::MAX);

    Some(MonitorLogical {
        x: monitor.logical_x.saturating_add(rel_x.clamp(0, max_rel_x)),
        y: monitor.logical_y.saturating_add(rel_y.clamp(0, max_rel_y)),
    })
}

#[must_use]
pub fn to_portal_point(
    pt: MonitorLogical,
    monitor: &MonitorGeometry,
    stream_node_id: u32,
) -> Option<PortalRemoteDesktopPoint> {
    let max_x = monitor
        .logical_x
        .saturating_add_unsigned(monitor.logical_width);
    let max_y = monitor
        .logical_y
        .saturating_add_unsigned(monitor.logical_height);
    if pt.x < monitor.logical_x || pt.x >= max_x || pt.y < monitor.logical_y || pt.y >= max_y {
        return None;
    }
    Some(PortalRemoteDesktopPoint {
        stream_node_id,
        x: f64::from(pt.x),
        y: f64::from(pt.y),
    })
}

#[must_use]
pub fn frame_to_logical(frame_x: u32, frame_y: u32, monitor: &MonitorGeometry) -> LogicalPoint {
    let clamped_x = if monitor.physical_width > 0 {
        frame_x.min(monitor.physical_width - 1)
    } else {
        frame_x
    };
    let clamped_y = if monitor.physical_height > 0 {
        frame_y.min(monitor.physical_height - 1)
    } else {
        frame_y
    };
    let mapped = buffer_to_monitor_logical(
        BufferPx {
            x: clamped_x,
            y: clamped_y,
        },
        monitor,
    )
    .unwrap_or(MonitorLogical {
        x: monitor.logical_x,
        y: monitor.logical_y,
    });
    LogicalPoint {
        x: mapped.x,
        y: mapped.y,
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
        assert_eq!(
            buffer_to_monitor_logical(BufferPx { x: 2000, y: 600 }, &primary_100),
            None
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
        assert!(to_portal_point(MonitorLogical { x: 1636, y: 200 }, &secondary, 42).is_some());
        assert!(to_portal_point(MonitorLogical { x: 100, y: 200 }, &secondary, 42).is_none());
    }
}
