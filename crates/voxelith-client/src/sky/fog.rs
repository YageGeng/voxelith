use bevy::prelude::*;
use voxelith_core::{BlockPos, CHUNK_SIZE};

use super::{Body, Lightmap, SkyColors, SkyLayer, SkyState, SkyView};
use crate::{
    ClientLight, WorldCamera, chunks::TerrainQuery, ui::Shown, view::CameraView,
};

/// One linear interval feeds both standard materials and the atmosphere buffer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct FogRange {
    pub(super) start: f32,
    pub(super) end: f32,
}

impl FogRange {
    /// Cover the outer tenth of the negotiated view, bounded in block units.
    fn view(view_radius: u32) -> Self {
        let end = view_radius as f32 * CHUNK_SIZE as f32;
        Self {
            start: end - (end / 10.).clamp(4., 64.),
            end,
        }
    }

    /// Blend atmospheric haze toward the weather-adjusted sky at short view distances.
    fn horizon(&self, colors: SkyColors) -> Vec3 {
        // The default sky limit is 32 reference chunks of 16 blocks. Our range is already in blocks.
        let distance = (self.end / 512.).clamp(0., 1.);
        let weight = 1. - (0.25 + 0.75 * distance).powf(0.25);
        colors.fog.lerp(colors.sky, weight)
    }

    /// See a little farther as the eyes adapt, but never to the other shore.
    fn underwater(vision: f32) -> Self {
        Self {
            start: -8.,
            end: 20. + 36. * vision,
        }
    }
}

impl From<FogRange> for FogFalloff {
    /// Share the linear range with the dome buffer and standard materials.
    fn from(range: FogRange) -> Self {
        Self::Linear {
            start: range.start,
            end: range.end,
        }
    }
}

#[derive(Resource, Default)]
// Other presentation systems can observe the current immersion state.
pub(crate) struct SkyEye {
    // Share the camera cell across latitude, fluid and temperature lookups.
    pub(super) cell: IVec3,
    // Eye position and adaptation differ on entry and during recovery in air.
    pub(crate) underwater: bool,
    seconds: f32,
}

impl SkyEye {
    /// Adapt quickly for 100 ticks and slowly for the remaining 500 at 20 ticks per second.
    fn vision(&self) -> f32 {
        let quick = (self.seconds / 5.).clamp(0., 1.);
        let slow = ((self.seconds - 5.) / 25.).clamp(0., 1.);
        0.6 * quick + (1. - 0.6) * slow
    }

    /// Brighten toward the full color of the haze before applying the light around the eyes.
    fn color(tint: [f32; 3], light: Vec3, vision: f32) -> Vec3 {
        let [r, g, b] = tint;
        let tint = Color::linear_rgb(r, g, b).to_srgba().to_vec3();
        tint * (0.45 + 0.55 * vision) * light
    }

    /// Resolve the fluid boundary once before any layer chooses its visibility or color.
    pub(crate) fn update(
        mut eye: ResMut<'_, Self>,
        time: Res<'_, Time<Real>>,
        camera: Single<'_, '_, &CameraView>,
        terrain: TerrainQuery<'_>,
        sky: Res<'_, SkyState>,
        mut layers: Query<
            '_,
            '_,
            (Option<&Body>, &mut Visibility),
            With<SkyLayer>,
        >,
    ) {
        // Third person can cross the water surface while the player stays put.
        eye.cell = camera.eye().floor().as_ivec3();
        // Sample the shared breathing boundary against client terrain.
        eye.underwater = camera.eye_underwater(|pos| terrain.fluid(pos));
        // Clouds and bodies share the same visibility decision at the water surface.
        for (body, mut visibility) in &mut layers {
            let hidden =
                eye.underwater || body.is_some_and(|body| !body.visible(&sky));
            visibility.set_if_neq(Visibility::shown(!hidden));
        }
        // Air fog returns immediately, but a quick second dive retains some adaptation.
        let rate = if eye.underwater { 1. } else { -10. };
        eye.seconds = (eye.seconds + rate * time.delta_secs()).clamp(0., 30.);
    }

    /// Apply standard fog and forward the same horizon and range to the dome and terrain.
    pub(super) fn apply(
        terrain: TerrainQuery<'_>,
        view: SkyView<'_>,
        lightmap: Res<'_, Lightmap>,
        levels: Option<Res<'_, ClientLight>>,
        mut camera: Single<'_, '_, &mut DistanceFog, With<WorldCamera>>,
        clear: ResMut<'_, ClearColor>,
    ) -> (Vec3, FogRange) {
        let SkyView { climate, sky, eye } = view;
        let (color, range) = if eye.underwater {
            // Whole steps keep the shared buffer unchanged for most frames.
            let vision = SkyState::quantize(eye.vision());
            // A pack may leave the haze of its fluid without a color.
            let pos = BlockPos(eye.cell);
            let tint = terrain
                .fog(pos)
                .map_or([1.; 3], |map| map.sample_with(climate.annual(pos)));
            // The water of a cave is as dark as its walls. Everywhere else the haze follows the
            // sky alone, independent of fire flicker, or the deep sea would be black.
            let light = levels
                .filter(|_| terrain.is_roofed_over(pos))
                .map_or(lightmap.open_sky(), |it| lightmap.at(it.sample(pos)));
            (
                Self::color(tint, light, vision),
                FogRange::underwater(vision),
            )
        } else {
            let range = FogRange::view(terrain.bounds.view_radius);
            (range.horizon(sky.colors), range)
        };
        camera.color = Color::srgb_from_array(color.to_array());
        camera.falloff = range.into();
        clear
            .map_unchanged(|clear| &mut clear.0)
            .set_if_neq(camera.color);
        (color, range)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        ClientContent, ClientState, Motion,
        chunks::{ClientChunks, WorldBounds},
        climate::{ClientClimate, ClientClock},
        render::RenderOrigin,
        sky::{CelestialMaterial, Environment, SkyMaterial, SkyViewPlugin},
        tests::Harness,
        view::Perspective,
    };
    use bevy::{ecs::system::RunSystemOnce, math::DVec3};
    use std::{path::Path, time::Duration};
    use voxelith_climate::{CalendarConfig, SunPosition};
    use voxelith_core::ColumnPos;
    use voxelith_core::{
        BlockId, BlockRegistry, ChunkPos, ChunkStorage, TintSample, WorldBorder,
    };
    use voxelith_protocol::PlayerPose;

    // Only the private sky bindings need a fixed sun instead of the live cycle.
    impl Harness {
        /// Put two stacked water cells in a negative column with air above them.
        pub(in crate::sky) fn view() -> Self {
            // Resolve water from the same pack as the client.
            let content = crate::tests::Harness::pack();
            let water = content.blocks.id("base:water-fresh").unwrap();
            let cell = BlockPos(IVec3::new(-1, 1, 0));
            let mut storage = ChunkStorage::Uniform(BlockId::AIR);
            storage.set(cell.local(), water);
            storage.set(BlockPos(cell.0 - IVec3::Y).local(), water);
            let mut chunks = ClientChunks::default();
            chunks.0.insert(cell.chunk(), storage.into());
            let mut welcome = Self::welcome(&content.blocks);
            welcome.pose.position = DVec3::new(-0.5, 2., 0.5);
            welcome.view_radius = 6;
            welcome.border = 100;
            welcome.time =
                CalendarConfig::default().new_world_in(Default::default());
            let mut session = Self::base();
            let app = &mut session.0;
            // Match VisibilityPlugin's required component without a renderer.
            app.register_required_components::<Mesh3d, Visibility>()
                .insert_resource(ClientContent(content))
                .init_resource::<crate::blanks::Blanks>()
                .init_resource::<crate::smithing::Anvils>()
                .insert_resource(ClientClimate::from(&welcome))
                .insert_resource(ClientClock::from(&welcome))
                .insert_resource(chunks)
                .insert_resource(WorldBounds {
                    view_radius: welcome.view_radius,
                    border: WorldBorder(welcome.border),
                })
                .insert_resource(Motion::from(welcome.pose))
                .init_resource::<SkyState>()
                .init_resource::<SkyEye>()
                .init_resource::<Assets<Image>>()
                .init_resource::<Assets<Mesh>>()
                .init_resource::<Assets<CelestialMaterial>>()
                // The dome and terrain now read the same fixed-size storage buffer.
                .init_resource::<Assets<bevy::render::storage::ShaderBuffer>>()
                .init_resource::<Assets<SkyMaterial>>()
                .insert_state(ClientState::Playing)
                // Sample the same interpolated camera as a windowed session.
                .init_resource::<RenderOrigin>()
                .init_resource::<Perspective>()
                .add_systems(OnEnter(ClientState::Playing), WorldCamera::spawn)
                .init_resource::<crate::Paused>()
                .add_systems(Update, WorldCamera::follow)
                // These fixtures supply a fixed sample and run the real presentation chain.
                .add_plugins(SkyViewPlugin);
            // Exercise the same base sprites and density map as client boot.
            let environment = Environment::load(
                Path::new(BlockRegistry::BUNDLED_CONTENT),
                &mut app.world_mut().resource_mut::<Assets<Image>>(),
            )
            .unwrap();
            app.insert_resource(environment);
            session
        }

        /// Read the haze of water at a temperature and a share of the open sea.
        fn haze(&self, mean: f32, sea: f32) -> Vec3 {
            let blocks = &self.0.world().resource::<ClientContent>().0.blocks;
            let water = blocks.id("base:water-salt").unwrap();
            let id = blocks.def(water).unwrap().art.fog.unwrap();
            let sample = TintSample::builder()
                .mean_temperature(mean)
                .rainfall(0.)
                .sea(sea)
                .build();
            let [r, g, b] =
                blocks.colormaps()[usize::from(id.0)].sample_with(sample);
            Color::linear_rgb(r, g, b).to_srgba().to_vec3()
        }

        /// Set the absolute eye height, advance real time and inspect the gameplay fog.
        pub(in crate::sky) fn frame(
            &mut self,
            y: f64,
            seconds: u64,
        ) -> DistanceFog {
            let world = self.0.world_mut();
            // Fixed-sun fixtures intentionally skip the live sky cycle.
            let sky = world.resource::<SkyState>();
            world.insert_resource(Lightmap(Lightmap::sample(
                sky.daylight,
                sky.rain,
                0.,
            )));
            world.resource_mut::<Motion>().pose.position.y =
                y - PlayerPose::EYE_HEIGHT;
            // Let the shared TimePlugin advance both real and virtual clocks once.
            world.insert_resource(
                bevy::time::TimeUpdateStrategy::ManualDuration(
                    Duration::from_secs(seconds),
                ),
            );
            self.0.update();
            let world = self.0.world_mut();
            world.query::<&DistanceFog>().single(world).unwrap().clone()
        }
    }

    /// Verify both the proportional range and its minimum fade width.
    #[test]
    fn fog_range_from_view_radius() {
        assert_eq!(
            FogRange::view(6),
            FogRange {
                start: 172.8,
                end: 192.
            }
        );
        assert_eq!(
            FogRange::view(1),
            FogRange {
                start: 28.,
                end: 32.
            }
        );
    }

    /// Check the noon blend for twelve reference chunks and the default sky distance cap.
    #[test]
    fn fog_color_blends_toward_sky_by_view_radius() {
        let mut view = Harness::view();
        view.0
            .world_mut()
            .resource_mut::<SkyState>()
            .refresh(SunPosition { elevation: 1. }, 0.);
        let fog = Vec3::new(192., 216., 255.);
        let sky = Vec3::new(120., 167., 255.);
        let weight = 1. - (0.25_f32 + 0.75 * 12. / 32.).powf(0.25);
        for (radius, expected) in
            [(6, fog.lerp(sky, weight)), (16, fog), (20, fog)]
        {
            view.0.world_mut().resource_mut::<WorldBounds>().view_radius =
                radius;
            let actual = view.frame(2., 0).color.to_srgba().to_vec3();
            assert!(actual.abs_diff_eq(expected / 255., 1. / 255.));
        }
    }

    /// Verify the camera uses the negotiated distance for every light and rain endpoint.
    #[test]
    fn horizon_tracks_daylight_and_weather() {
        let mut view = Harness::view();
        for (degrees, daylight) in [(-90_f32, 0.), (0., 0.5), (90., 1.)] {
            for rain in [0., 1.] {
                view.0.world_mut().resource_mut::<SkyState>().refresh(
                    SunPosition {
                        elevation: degrees.to_radians(),
                    },
                    rain,
                );
                let fog = view.frame(2., 0);
                assert_eq!(
                    fog.color.to_srgba().to_vec3(),
                    FogRange::view(6).horizon(SkyColors::at(daylight, rain))
                );
            }
        }
    }

    /// Test both sides of the exact top boundary and a submerged cell seam.
    #[test]
    fn eye_above_lowered_surface_is_not_underwater() {
        let mut view = Harness::view();
        for (y, wet) in [(1.9, false), (1.8, true), (1.875, false), (0.9, true)]
        {
            let fog = view.frame(y, 1);
            assert_eq!(
                matches!(fog.falloff, FogFalloff::Linear { start, .. } if start < 0.),
                wet
            );
        }
    }

    /// Moving the camera through a surface changes fog without moving the player's eyes.
    #[test]
    fn immersion_follows_the_camera() {
        let mut view = Harness::view();
        for (perspective, wet) in [
            (Perspective::First, true),
            (Perspective::Back, false),
            (Perspective::Front, false),
        ] {
            view.0.insert_resource(perspective);
            view.frame(1.8, 0);
            assert_eq!(view.0.world().resource::<SkyEye>().underwater, wet);
        }
        // Now the player is dry and the back camera is inside the same water column.
        view.0.world_mut().resource_mut::<Motion>().pose.position.z = -3.5;
        view.0.insert_resource(Perspective::Back);
        view.frame(1.8, 0);
        assert!(view.0.world().resource::<SkyEye>().underwater);
    }

    /// Restore air fog immediately and decay adaptation ten times faster between dives.
    #[test]
    fn underwater_fog_ramps() {
        let mut view = Harness::view();
        for (y, dt, expected) in [
            (1.8, 0, (-8., 20.)),
            // Five seconds give a vision of 0.6, which rounds to 154/256.
            (1.8, 5, (-8., 41.65625)),
            (1.8, 25, (-8., 56.)),
            (1.9, 1, (172.8, 192.)),
            // A second dive after one second in air retains twenty seconds of adaptation.
            (1.8, 0, (-8., 50.234375)),
            (1.9, 2, (172.8, 192.)),
        ] {
            let FogFalloff::Linear { start, end } = view.frame(y, dt).falloff
            else {
                unreachable!("linear camera fog")
            };
            assert!(Vec2::new(start, end).abs_diff_eq(expected.into(), 1e-5));
        }
        assert!(
            view.0.world().resource::<SkyEye>().seconds.abs() < f32::EPSILON
        );
    }

    /// Apply the same vision curve to the color as to the range.
    #[test]
    fn underwater_fog_brightens_with_water_vision() {
        let mut view = Harness::view();
        view.0
            .world_mut()
            .resource_mut::<SkyState>()
            .refresh(SunPosition { elevation: 1. }, 0.);
        // The cell has no climate of its own, so it takes that of a mild lake.
        let mild = view.haze(20., 0.);
        for (dt, share) in [(0, 0.45), (5, 0.45 + 0.55 * 154. / 256.), (25, 1.)]
        {
            let actual = view.frame(1.8, dt).color.to_srgba().to_vec3();
            assert!(actual.abs_diff_eq(mild * share, 1e-6));
        }
    }

    /// The midnight tint must retain the channel ratios of open-sky lighting.
    #[test]
    fn underwater_fog_dims_at_night() {
        let mut view = Harness::view();
        let [day, night] = [90_f32, -90.].map(|degrees| {
            view.0.world_mut().resource_mut::<SkyState>().refresh(
                SunPosition {
                    elevation: degrees.to_radians(),
                },
                0.,
            );
            view.frame(1.8, 0).color.to_srgba().to_vec3()
        });
        assert!(night.cmplt(day).all());
        let ratio = Lightmap::sample(0., 0., 0.)[Lightmap::OPEN_SKY]
            / Lightmap::sample(1., 0., 0.)[Lightmap::OPEN_SKY];
        assert!((night / day).abs_diff_eq(ratio.truncate(), 1e-6));
        // Full adaptation must not normalize away the night lighting.
        let adapted = view.frame(1.8, 30).color.to_srgba().to_vec3();
        assert!(adapted.abs_diff_eq(night / 0.45, 1e-6));
    }

    /// The water of a cave shows no daylight, but the light of a fire in it. Below the open sky
    /// neither of them matters.
    #[test]
    fn the_haze_of_a_cave_is_as_dark_as_its_walls() {
        let mut view = Harness::view();
        view.0
            .world_mut()
            .resource_mut::<SkyState>()
            .refresh(SunPosition { elevation: 1. }, 0.);
        view.frame(1.8, 0);
        let open = view.frame(1.8, 0).color.to_srgba().to_vec3();
        let world = view.0.world_mut();
        let blocks = &world.resource::<ClientContent>().0.blocks;
        let [rock, torch] =
            ["base:granite", "base:torch"].map(|code| blocks.id(code).unwrap());
        let chunk = BlockPos(IVec3::NEG_X).chunk();
        // Rock around the two cells of water and the air above them.
        let mut storage = ChunkStorage::Uniform(rock);
        for y in 0..4 {
            let at = BlockPos(IVec3::new(-1, y, 0));
            let old =
                world.resource::<ClientChunks>().0[&chunk].get(at.local());
            storage.set(at.local(), old);
        }
        let [dark, lit] = [None, Some(torch)].map(|fire| {
            let world = view.0.world_mut();
            if let Some(fire) = fire {
                storage.set(BlockPos(IVec3::new(-1, 2, 0)).local(), fire);
            }
            let mut chunks = world.resource_mut::<ClientChunks>();
            for pos in ChunkPos::column_layers(chunk.column()) {
                let air = ChunkStorage::Uniform(BlockId::AIR);
                chunks.0.insert(pos, air.into());
            }
            chunks.0.insert(chunk, storage.clone().into());
            let blocks = ClientChunks(chunks.0.clone(), default());
            world.run_system_once(ClientLight::install).unwrap();
            let mut light = world.resource_mut::<ClientLight>();
            light.levels.light_column(chunk.column(), &blocks);
            view.frame(1.8, 0).color.to_srgba().to_vec3()
        });
        assert!((dark * 5.).cmplt(open).all(), "{dark} in {open}");
        assert!((dark * 3.).cmplt(lit).all(), "{dark} beside {lit}");
    }

    /// The haze turns from the green of a lake to the blue of the sea without a step.
    #[test]
    fn haze_follows_the_way_to_the_sea() {
        let mut view = Harness::view();
        view.0
            .world_mut()
            .resource_mut::<SkyState>()
            .refresh(SunPosition { elevation: 1. }, 0.);
        // The first frame only starts the clock. Then the eyes adapt completely.
        view.frame(1.8, 0);
        view.frame(1.8, 30);
        for sea in [0_u8, 64, 128, 192, 255] {
            let mut climate =
                view.0.world_mut().resource_mut::<ClientClimate>();
            climate.insert(Harness::climate_of(
                ColumnPos(IVec2::NEG_X),
                24,
                0,
                sea,
            ));
            let color = view.frame(1.8, 0).color.to_srgba().to_vec3();
            let expected = view.haze(12., f32::from(sea) / 255.);
            assert!(color.abs_diff_eq(expected, 1e-6), "{sea}: {color}");
        }
    }

    /// A fluid without a map keeps a neutral haze, so that packs may leave it out.
    #[test]
    fn haze_without_a_map_is_white() {
        let mut view = Harness::view();
        // The first frame places the camera and samples the light.
        view.frame(1.8, 0);
        let world = view.0.world_mut();
        world.insert_resource(SkyEye {
            underwater: true,
            seconds: 30.,
            ..default()
        });
        let (white, _) = world.run_system_once(SkyEye::apply).unwrap();
        let sky = world.resource::<Lightmap>().open_sky();
        assert!(white.abs_diff_eq(sky, 1e-6), "{white}");
    }
}
