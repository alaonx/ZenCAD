//! Z-Up 工业 CAD 轨道相机（支持正交/透视切换、平滑视角动画与屏幕射线拾取）。

use glam::{Mat4, Vec2, Vec3, Vec4};
use zencad_3d::{Aabb, Ray};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectionMode {
    Perspective,
    Orthographic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewPreset {
    Front,
    Back,
    Right,
    Left,
    Top,
    Bottom,
    Iso,
}

impl ViewPreset {
    pub fn label(self) -> &'static str {
        match self {
            Self::Front => "前视",
            Self::Back => "后视",
            Self::Right => "右视",
            Self::Left => "左视",
            Self::Top => "顶视",
            Self::Bottom => "底视",
            Self::Iso => "等轴测",
        }
    }

    pub fn angles(self) -> (f32, f32) {
        use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};
        match self {
            Self::Front => (0.0, 0.0),
            Self::Back => (PI, 0.0),
            Self::Right => (FRAC_PI_2, 0.0),
            Self::Left => (-FRAC_PI_2, 0.0),
            Self::Top => (0.0, FRAC_PI_2 - 0.001),
            Self::Bottom => (0.0, -FRAC_PI_2 + 0.001),
            Self::Iso => (FRAC_PI_4, 0.615_479_7),
        }
    }
}

#[derive(Debug, Clone)]
pub struct OrbitCamera {
    pub target: Vec3,
    pub distance: f32,
    pub yaw: f32,
    pub pitch: f32,
    pub fov_y_rad: f32,
    pub projection: ProjectionMode,
    anim_goal: Option<(Vec3, f32, f32, f32)>,
}

impl Default for OrbitCamera {
    fn default() -> Self {
        let (yaw, pitch) = ViewPreset::Iso.angles();
        Self {
            target: Vec3::ZERO,
            distance: 260.0,
            yaw,
            pitch,
            fov_y_rad: 38.0_f32.to_radians(),
            projection: ProjectionMode::Perspective,
            anim_goal: None,
        }
    }
}

impl OrbitCamera {
    pub fn eye_position(&self) -> Vec3 {
        let cp = self.pitch.cos();
        let sp = self.pitch.sin();
        let dir = Vec3::new(self.yaw.sin() * cp, -self.yaw.cos() * cp, sp);
        self.target + dir * self.distance.max(0.01)
    }

    pub fn forward(&self) -> Vec3 {
        (self.target - self.eye_position()).normalize_or_zero()
    }

    pub fn right(&self) -> Vec3 {
        let f = self.forward();
        let r = f.cross(Vec3::Z);
        if r.length_squared() < 1e-6 {
            Vec3::new(self.yaw.cos(), self.yaw.sin(), 0.0).normalize_or_zero()
        } else {
            r.normalize()
        }
    }

    pub fn up(&self) -> Vec3 {
        self.right().cross(self.forward()).normalize_or_zero()
    }

    pub fn view_matrix(&self) -> Mat4 {
        Mat4::look_at_rh(self.eye_position(), self.target, self.up())
    }

    pub fn projection_matrix(&self, aspect: f32) -> Mat4 {
        let aspect = aspect.max(0.05);
        let near = (self.distance * 0.002).clamp(0.05, 50.0);
        let far = (self.distance * 40.0).max(5000.0);
        match self.projection {
            ProjectionMode::Perspective => Mat4::perspective_rh(self.fov_y_rad, aspect, near, far),
            ProjectionMode::Orthographic => {
                let half_h = self.distance * (self.fov_y_rad * 0.5).tan();
                let half_w = half_h * aspect;
                Mat4::orthographic_rh(-half_w, half_w, -half_h, half_h, -far * 0.5, far)
            }
        }
    }

    pub fn view_proj_matrix(&self, aspect: f32) -> Mat4 {
        self.projection_matrix(aspect) * self.view_matrix()
    }

    pub fn orbit(&mut self, delta_px: Vec2) {
        self.anim_goal = None;
        self.yaw -= delta_px.x * 0.0075;
        self.pitch = (self.pitch + delta_px.y * 0.0075).clamp(-1.568, 1.568);
    }

    pub fn pan(&mut self, delta_px: Vec2, viewport_h: f32) {
        self.anim_goal = None;
        let world_h = 2.0 * self.distance * (self.fov_y_rad * 0.5).tan();
        let scale = world_h / viewport_h.max(1.0);
        let right = self.right();
        let up = self.up();
        self.target += (-right * delta_px.x + up * delta_px.y) * scale;
    }

    pub fn zoom(&mut self, scroll_delta: f32) {
        self.anim_goal = None;
        let factor = (-scroll_delta * 0.0018).exp().clamp(0.65, 1.55);
        self.distance = (self.distance * factor).clamp(0.5, 500_000.0);
    }

    pub fn fit_bounds(&mut self, bounds: &Aabb, animate: bool) {
        if !bounds.is_valid() {
            return;
        }
        let center = bounds.center();
        let radius = (bounds.diagonal() * 0.5).max(1.0);
        let dist = (radius / (self.fov_y_rad * 0.5).sin()) * 1.18;
        if animate {
            self.anim_goal = Some((center, dist, self.yaw, self.pitch));
        } else {
            self.target = center;
            self.distance = dist;
            self.anim_goal = None;
        }
    }

    pub fn animate_to_preset(&mut self, preset: ViewPreset, bounds: Option<&Aabb>) {
        let (yaw, pitch) = preset.angles();
        let (target, dist) = if let Some(b) = bounds.filter(|b| b.is_valid()) {
            let radius = (b.diagonal() * 0.5).max(1.0);
            (b.center(), (radius / (self.fov_y_rad * 0.5).sin()) * 1.18)
        } else {
            (self.target, self.distance)
        };
        self.anim_goal = Some((target, dist, yaw, pitch));
    }

    pub fn tick_animation(&mut self, dt_sec: f32) -> bool {
        let Some((gt, gd, gy, gp)) = self.anim_goal else {
            return false;
        };
        let t = (1.0 - (-dt_sec * 14.0).exp()).clamp(0.05, 1.0);
        self.target = self.target.lerp(gt, t);
        self.distance += (gd - self.distance) * t;

        let mut dy = (gy - self.yaw) % std::f32::consts::TAU;
        if dy > std::f32::consts::PI {
            dy -= std::f32::consts::TAU;
        } else if dy < -std::f32::consts::PI {
            dy += std::f32::consts::TAU;
        }
        self.yaw += dy * t;
        self.pitch += (gp - self.pitch) * t;

        let done = (self.target - gt).length() < 0.02
            && (self.distance - gd).abs() < 0.02
            && dy.abs() < 0.003
            && (self.pitch - gp).abs() < 0.003;
        if done {
            self.target = gt;
            self.distance = gd;
            self.yaw = gy;
            self.pitch = gp;
            self.anim_goal = None;
            false
        } else {
            true
        }
    }

    pub fn screen_to_ray(&self, local_xy: Vec2, viewport_size: Vec2) -> Ray {
        let w = viewport_size.x.max(1.0);
        let h = viewport_size.y.max(1.0);
        let ndc_x = (local_xy.x / w) * 2.0 - 1.0;
        let ndc_y = 1.0 - (local_xy.y / h) * 2.0;

        let inv_vp = self.view_proj_matrix(w / h).inverse();
        let p_near_h = inv_vp * Vec4::new(ndc_x, ndc_y, 0.0, 1.0);
        let p_far_h = inv_vp * Vec4::new(ndc_x, ndc_y, 1.0, 1.0);
        let p_near = p_near_h.truncate() / p_near_h.w.max(1e-6);
        let p_far = p_far_h.truncate() / p_far_h.w.max(1e-6);

        match self.projection {
            ProjectionMode::Perspective => {
                let eye = self.eye_position();
                Ray::new(eye, p_far - eye)
            }
            ProjectionMode::Orthographic => Ray::new(p_near, p_far - p_near),
        }
    }

    pub fn world_to_screen(&self, world_pt: Vec3, viewport_size: Vec2) -> Option<Vec2> {
        let w = viewport_size.x.max(1.0);
        let h = viewport_size.y.max(1.0);
        let clip = self.view_proj_matrix(w / h) * Vec4::new(world_pt.x, world_pt.y, world_pt.z, 1.0);
        if clip.w <= 1e-5 {
            return None;
        }
        let ndc = clip.truncate() / clip.w;
        if ndc.z < 0.0 || ndc.z > 1.0 {
            return None;
        }
        Some(Vec2::new((ndc.x * 0.5 + 0.5) * w, (0.5 - ndc.y * 0.5) * h))
    }
}
