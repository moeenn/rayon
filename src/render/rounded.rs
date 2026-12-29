use smithay::{
    backend::renderer::{
        element::{
            Element, Id, Kind, RenderElement, UnderlyingStorage,
            surface::WaylandSurfaceRenderElement,
        },
        gles::{GlesError, GlesFrame, GlesRenderer, GlesTexProgram, Uniform, UniformValue},
        utils::{CommitCounter, DamageSet, OpaqueRegions},
    },
    utils::{Buffer, Physical, Point, Rectangle, Scale, Transform},
};

/// A window surface drawn through the rounded-corner texture shader.
#[derive(Debug)]
pub struct RoundedSurfaceElement {
    inner: WaylandSurfaceRenderElement<GlesRenderer>,
    program: GlesTexProgram,
    /// Window geometry in output-relative physical coordinates.
    geometry: Rectangle<f64, Physical>,
    radius: f32,
}

impl RoundedSurfaceElement {
    pub fn new(
        inner: WaylandSurfaceRenderElement<GlesRenderer>,
        program: GlesTexProgram,
        geometry: Rectangle<f64, Physical>,
        radius: f32,
    ) -> Self {
        Self {
            inner,
            program,
            geometry,
            radius,
        }
    }

    /// Builds the matrix mapping texture coordinates to coordinates normalized to the
    /// window geometry, so the shader knows where each fragment lies within the window.
    #[expect(clippy::cast_possible_truncation, reason = "shader uniforms are f32")]
    fn input_to_geo(&self, dst: Rectangle<i32, Physical>) -> [f32; 9] {
        let buf = self.inner.buffer_size().to_f64();
        let src = self.inner.view().src;
        let dst = dst.to_f64();
        let geo = self.geometry;

        // v -> element-local [0, 1]: (v - src.loc / buf) * (buf / src.size)
        // local -> geometry [0, 1]: (dst.loc + local * dst.size - geo.loc) / geo.size
        let ax = buf.w / src.size.w * dst.size.w / geo.size.w;
        let ay = buf.h / src.size.h * dst.size.h / geo.size.h;
        let bx = (-src.loc.x / src.size.w * dst.size.w + dst.loc.x - geo.loc.x) / geo.size.w;
        let by = (-src.loc.y / src.size.h * dst.size.h + dst.loc.y - geo.loc.y) / geo.size.h;

        // Column-major.
        [
            ax as f32, 0.0, 0.0, 0.0, ay as f32, 0.0, bx as f32, by as f32, 1.0,
        ]
    }
}

impl Element for RoundedSurfaceElement {
    fn id(&self) -> &Id {
        self.inner.id()
    }

    fn current_commit(&self) -> CommitCounter {
        self.inner.current_commit()
    }

    fn src(&self) -> Rectangle<f64, Buffer> {
        self.inner.src()
    }

    fn geometry(&self, scale: Scale<f64>) -> Rectangle<i32, Physical> {
        self.inner.geometry(scale)
    }

    fn location(&self, scale: Scale<f64>) -> Point<i32, Physical> {
        self.inner.location(scale)
    }

    fn transform(&self) -> Transform {
        self.inner.transform()
    }

    fn damage_since(
        &self,
        scale: Scale<f64>,
        commit: Option<CommitCounter>,
    ) -> DamageSet<i32, Physical> {
        self.inner.damage_since(scale, commit)
    }

    fn opaque_regions(&self, scale: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        // Corners are transparent now; only keep the parts that cannot touch them.
        #[expect(
            clippy::cast_possible_truncation,
            reason = "radii are small whole numbers"
        )]
        let r = self.radius.ceil() as i32;
        let geo = self.geometry.to_i32_round::<i32>();
        let safe = [
            Rectangle::new(
                (geo.loc.x + r, geo.loc.y).into(),
                (geo.size.w - 2 * r, geo.size.h).into(),
            ),
            Rectangle::new(
                (geo.loc.x, geo.loc.y + r).into(),
                (geo.size.w, geo.size.h - 2 * r).into(),
            ),
        ];
        let loc = self.inner.geometry(scale).loc;
        self.inner
            .opaque_regions(scale)
            .into_iter()
            .flat_map(|region| {
                let global = Rectangle::new(region.loc + loc, region.size);
                safe.iter()
                    .filter_map(move |s| global.intersection(*s))
                    .map(move |r| Rectangle::new(r.loc - loc, r.size))
            })
            .collect()
    }

    fn alpha(&self) -> f32 {
        self.inner.alpha()
    }

    fn kind(&self) -> Kind {
        self.inner.kind()
    }
}

impl RenderElement<GlesRenderer> for RoundedSurfaceElement {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
    ) -> Result<(), GlesError> {
        #[expect(clippy::cast_possible_truncation, reason = "shader uniforms are f32")]
        let uniforms = vec![
            Uniform::new(
                "geo_size",
                (self.geometry.size.w as f32, self.geometry.size.h as f32),
            ),
            Uniform::new("radius", self.radius),
            Uniform::new(
                "input_to_geo",
                UniformValue::Matrix3x3 {
                    matrices: vec![self.input_to_geo(dst)],
                    transpose: false,
                },
            ),
        ];
        frame.override_default_tex_program(self.program.clone(), uniforms);
        let result = RenderElement::<GlesRenderer>::draw(
            &self.inner,
            frame,
            src,
            dst,
            damage,
            opaque_regions,
        );
        frame.clear_tex_program_override();
        result
    }

    fn underlying_storage(&self, _renderer: &mut GlesRenderer) -> Option<UnderlyingStorage<'_>> {
        // Never scan out directly: that would skip the corner clipping.
        None
    }
}
