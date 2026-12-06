use std::io;

/// Run one GDI presentation attempt. Transient desktop/display errors (such as
/// `ERROR_INVALID_HANDLE` while locked, sleeping, or signing in) discard the
/// cached presenter state so the next repaint recreates fresh GDI handles.
pub(crate) fn present_or_recover<P, T>(
    presenter: &mut P,
    present: impl FnOnce(&mut P) -> io::Result<T>,
) -> Result<T, io::Error>
where
    P: Default,
{
    present(presenter).inspect_err(|_| {
        *presenter = P::default();
    })
}

#[cfg(test)]
mod tests {
    use super::present_or_recover;
    use aion_cpu_renderer::Rasterizer;
    use egui::{
        epaint::{ImageDelta, Mesh, Primitive, Vertex},
        ClippedPrimitive, Color32, ColorImage, Rect, TextureId, TextureOptions, TexturesDelta,
    };
    use std::io;

    #[derive(Debug, Default, PartialEq, Eq)]
    struct FakePresenter {
        generation: u32,
        cached_dib: bool,
    }

    #[test]
    fn forced_gdi_error_resets_presenter_and_recovers_on_next_frame() {
        let mut presenter = FakePresenter {
            generation: 1,
            cached_dib: true,
        };

        // Simulate ERROR_INVALID_HANDLE (os error 6) during lock/sleep/logon.
        let err = present_or_recover(&mut presenter, |_| {
            Err::<u32, _>(io::Error::from_raw_os_error(6))
        })
        .unwrap_err();
        assert_eq!(err.raw_os_error(), Some(6));
        assert_eq!(
            presenter,
            FakePresenter::default(),
            "stale cached GDI handles must be discarded on failure"
        );

        // Consecutive failure while desktop is still unavailable stays recoverable.
        let err2 = present_or_recover(&mut presenter, |_| {
            Err::<u32, _>(io::Error::from_raw_os_error(6))
        })
        .unwrap_err();
        assert_eq!(err2.raw_os_error(), Some(6));
        assert_eq!(presenter, FakePresenter::default());

        // Once desktop/display recovers, presentation rebuilds fresh state and succeeds.
        let timing = present_or_recover(&mut presenter, |p| {
            assert!(!p.cached_dib);
            p.generation = 2;
            p.cached_dib = true;
            Ok(42u32)
        })
        .expect("next frame after desktop recovery must succeed");
        assert_eq!(timing, 42);
        assert!(presenter.cached_dib);
        assert_eq!(presenter.generation, 2);
    }

    #[test]
    fn failed_present_preserves_rasterizer_texture_sync_for_next_frame() {
        let mut raster = Rasterizer::default();
        let mut presenter = FakePresenter {
            generation: 1,
            cached_dib: true,
        };
        let tex_id = TextureId::Managed(7);
        let mut delta = TexturesDelta::default();
        delta.push(
            tex_id,
            ImageDelta::full(
                ColorImage::filled([2, 2], Color32::from_rgb(16, 185, 129)),
                TextureOptions::LINEAR,
            ),
        );

        let mut mesh = Mesh::with_texture(tex_id);
        let white = Color32::WHITE;
        mesh.vertices = vec![
            Vertex {
                pos: egui::pos2(0.0, 0.0),
                uv: egui::pos2(0.0, 0.0),
                color: white,
            },
            Vertex {
                pos: egui::pos2(4.0, 0.0),
                uv: egui::pos2(1.0, 0.0),
                color: white,
            },
            Vertex {
                pos: egui::pos2(4.0, 4.0),
                uv: egui::pos2(1.0, 1.0),
                color: white,
            },
        ];
        mesh.indices = vec![0, 1, 2];
        let prim = ClippedPrimitive {
            clip_rect: Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(4.0, 4.0)),
            primitive: Primitive::Mesh(mesh),
        };

        // Frame 1: texture upload + rasterize succeed, GDI present fails.
        raster.update(&mut delta).unwrap();
        raster
            .render([4, 4], 1.0, Color32::BLACK, std::slice::from_ref(&prim))
            .unwrap();
        assert!(present_or_recover(&mut presenter, |_| {
            Err::<(), _>(io::Error::from_raw_os_error(6))
        })
        .is_err());
        raster.free(&mut delta);
        delta.clear();
        assert_eq!(presenter, FakePresenter::default());

        // Frame 2: delta is empty (texture already uploaded on frame 1);
        // rasterizing and presenting must succeed without "Missing CPU texture".
        raster.update(&mut delta).unwrap();
        raster
            .render([4, 4], 1.0, Color32::BLACK, std::slice::from_ref(&prim))
            .unwrap();
        present_or_recover(&mut presenter, |p| {
            p.cached_dib = true;
            Ok(())
        })
        .unwrap();
        assert!(presenter.cached_dib);
    }
}
