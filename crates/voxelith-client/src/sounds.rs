//! Let the player hear animals, weapons and traps from where they are.
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Cursor,
    path::Path,
    sync::Arc,
};

use bevy::{
    audio::{Source, Volume},
    math::DVec3,
    prelude::*,
};
use rodio::Decoder;
use typed_builder::TypedBuilder;
use voxelith_core::{AnimalBook, Call};
use voxelith_protocol::{AnimalCall, Noise, WorldNoise};

use crate::{
    ClientSet, ClientState, Paused, Settings, WorldCamera, bees::Hum,
    felling::Thud, render::RenderOrigin, shafts::Rumble,
};

pub(crate) struct SoundPlugin;

impl Plugin for SoundPlugin {
    /// Only windowed boot loads sounds, and a device may still be missing then.
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            // A new sound competes with the others as they are heard from here.
            (Voice::follow, Voice::play.run_if(not(Paused::is_paused)))
                .chain()
                .after(WorldCamera::follow)
                .in_set(ClientSet::Present)
                .run_if(resource_exists::<Sounds>),
        )
        .add_systems(Startup, Sounds::listen.run_if(resource_exists::<Sounds>));
    }
}

/// Every sound of the packs, decoded only while it plays.
#[derive(Resource)]
pub(crate) struct Sounds {
    /// Several recordings of the same call keep a herd from sounding like a machine.
    calls: HashMap<Arc<str>, HashMap<Call, Vec<Handle<AudioSource>>>>,
    /// Everything that is no call, by the name of its file.
    noises: HashMap<String, Handle<AudioSource>>,
}

impl Sounds {
    /// How far apart the ears are around voices at a distance of one.
    ///
    /// The mixer lets the far ear hear more of a nearby sound than it should. At this width
    /// the near ear still gets almost three times as much from the side, and no direction is
    /// much louder than the others. Closer ears hear nearly the same.
    const EARS: f32 = 2.4;
    /// One channel, since the direction comes from the place, and one rate for all.
    const FORMAT: (u16, u32) = (1, 44_100);

    /// Read all files. A sound that cannot be read stays silent and leaves a log.
    pub(crate) fn load(
        root: &Path,
        animals: &AnimalBook,
        sources: &mut Assets<AudioSource>,
    ) -> Self {
        let mut open = |path: &Path| {
            let source = fs::read(path)
                .map_err(|err| err.to_string())
                .and_then(Self::check)
                .inspect_err(|reason| {
                    tracing::warn!(
                        "no sound from {}: {reason}",
                        path.display()
                    );
                })
                .ok()?;
            Some(sources.add(source))
        };
        let mut calls = HashMap::new();
        for (_, def) in animals.iter() {
            let files = def.sounds.iter().map(|(&call, files)| {
                let files = files.iter().filter_map(|path| open(path));
                (call, files.collect())
            });
            calls.insert(Arc::clone(&def.code), files.collect());
        }
        let called: HashSet<_> = animals
            .iter()
            .flat_map(|(_, def)| def.sounds.values().flatten())
            .collect();
        let directory = root.join("base/sounds");
        let files = fs::read_dir(&directory).inspect_err(|err| {
            tracing::warn!("no noises in {}: {err}", directory.display());
        });
        let noises: HashMap<_, _> = files
            .into_iter()
            .flatten()
            .filter_map(|file| {
                let path = file.ok()?.path();
                let sound = path.extension()? == "ogg";
                // The packs name their files by the real path.
                if !sound || called.contains(&path.canonicalize().ok()?) {
                    return None;
                }
                let name = path.file_stem()?.to_str()?.to_owned();
                Some((name, open(&path)?))
            })
            .collect();
        tracing::info!(
            "loaded the sounds of {} animals and {} noises",
            calls.len(),
            noises.len()
        );
        Self { calls, noises }
    }

    /// Decode the beginning like the player will, which panics on anything that it cannot
    /// read.
    fn check(bytes: Vec<u8>) -> Result<AudioSource, String> {
        let source = AudioSource {
            bytes: bytes.into(),
        };
        let mut sound = Decoder::builder()
            .with_byte_len(source.bytes.len() as u64)
            .with_data(Cursor::new(source.clone()))
            .build()
            .map_err(|err| err.to_string())?;
        let format = (sound.channels().get(), sound.sample_rate().get());
        if format != Self::FORMAT {
            return Err(format!("{format:?} channels and samples per second"));
        }
        sound.next().ok_or("nothing to hear")?;
        Ok(source)
    }

    /// Keep one pair of ears in the middle. Voices move around them instead.
    fn listen(mut commands: Commands<'_, '_>) {
        commands.spawn(SpatialListener::new(Self::EARS));
    }

    /// Name the recording of a noise.
    fn file(noise: Noise) -> &'static str {
        match noise {
            Noise::BowShot => "bow-shot",
            Noise::ArrowHit => "arrow-hit",
            Noise::TrapShut => "trap-shut",
            Noise::Milking => "milking",
            Noise::Shearing => "shearing",
            Noise::ShieldBlock => "shield-block",
            Noise::AngryBees => "bees-angry",
            Noise::LineCast => "line-cast",
            Noise::FishBite => "fish-bite",
            Noise::FishLanded => "fish-landed",
            Noise::Panning => "panning",
            Noise::Hammer => "hammer",
            Noise::Bell => "bell",
            Noise::Pouring => "pouring",
            Noise::Crushing => "crushing",
            Noise::Snap => "shaft-snap",
            Noise::Strip => "gear-strip",
            Noise::Chain => "chain-snap",
            Noise::Shift => "gear-shift",
            Noise::Bellows => "bellows-puff",
            Noise::Grease => "grease",
            Noise::Helve => "helve-thud",
            Noise::Slag => "slag-crack",
            Noise::Pour => "liquid-pour",
            Noise::Draw => "liquid-draw",
            Noise::Lid => "barrel-lid",
            Noise::Quench => "quench",
            Noise::Crack => "quench-crack",
            Noise::Scrape => "hide-scrape",
            Noise::Hopper => "hopper",
        }
    }

    /// Find the recording of a noise by the name of its file.
    fn noise(&self, name: &str) -> Option<&Handle<AudioSource>> {
        let source = self.noises.get(name);
        if source.is_none() {
            tracing::warn!("no recording of {name}");
        }
        source
    }
}

/// One sound on its way to the ears.
#[derive(Component, TypedBuilder)]
struct Voice {
    at: DVec3,
    /// How far it can be heard, in blocks.
    reach: f64,
    /// How loud it arrives, before the volume of the settings.
    gain: f32,
    /// Seconds that it has waited for a device.
    #[builder(default)]
    waited: f32,
}

/// Every playing sound, with its sink once a device has taken it.
type Voices<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut Voice,
        &'static mut Transform,
        Option<&'static mut SpatialAudioSink>,
    ),
    Without<WorldCamera>,
>;

/// Everything that can start a sound: animals, other noises, bees, trees and mills.
type News<'w, 's> = (
    MessageReader<'w, 's, AnimalCall>,
    MessageReader<'w, 's, WorldNoise>,
    MessageReader<'w, 's, Hum>,
    MessageReader<'w, 's, Thud>,
    MessageReader<'w, 's, Rumble>,
);

impl Voice {
    /// More than this many at once only make noise.
    const LIMIT: usize = 16;
    /// What is left at the edge of the reach, where a howl can still be told from silence.
    const FAINT: f32 = 0.1;
    /// Make up for what the mixer takes away, without ever exceeding the recording.
    const MIX: f32 = 1.8;
    /// The recording of a calm hive, which no server reports.
    const HUM: &str = "bees-hum";
    /// The recording of a tree that comes down, which goes with the terrain.
    const THUD: &str = "tree-fall";
    /// Every sound plays up to this much faster or slower.
    const PITCH: f32 = 0.06;
    /// Without a device nothing ever plays, so nothing may pile up either.
    const PATIENCE: f32 = 1.;

    /// Grow quieter by the same factor with each step away.
    fn gain(distance: f64, reach: f64) -> f32 {
        Self::FAINT.powf((distance / reach) as f32)
    }

    /// Follow the ear, which hears half of the energy as much more than half as loud.
    fn loudness(volume: f32) -> f32 {
        volume * volume
    }

    /// Combine everything that decides how loud a sound of this gain plays.
    fn volume(gain: f32, settings: &Settings) -> Volume {
        Volume::Linear(gain * Self::loudness(settings.volume) * Self::MIX)
    }

    /// Start whatever the server reports, and let the loudest win once there are too many.
    fn play(
        mut commands: Commands<'_, '_>,
        (sounds, settings): (Res<'_, Sounds>, Res<'_, Settings>),
        origin: Res<'_, RenderOrigin>,
        camera: Single<'_, '_, &Transform, With<WorldCamera>>,
        (mut calls, mut noises, mut hums, mut thuds, mut rumbles): News<'_, '_>,
        voices: Query<'_, '_, (Entity, &Self)>,
    ) {
        // Nothing old may be heard once the volume goes up.
        if settings.volume <= 0. {
            calls.clear();
            noises.clear();
            hums.clear();
            thuds.clear();
            rumbles.clear();
        }
        if calls.is_empty()
            && noises.is_empty()
            && hums.is_empty()
            && thuds.is_empty()
            && rumbles.is_empty()
        {
            return;
        }
        let calls = calls.read().filter_map(|call| {
            let known = sounds.calls.get(&call.species)?;
            let source = fastrand::choice(known.get(&call.call)?)?;
            Some((source, call.position, call.call.reach()))
        });
        let noises = noises
            .read()
            .map(|it| (Sounds::file(it.noise), it.position))
            .chain(hums.read().map(|hum| (Self::HUM, hum.0)))
            .chain(thuds.read().map(|thud| (Self::THUD, thud.0)))
            .chain(rumbles.read().map(|it| (it.sound, it.at)))
            .filter_map(|(name, position)| {
                Some((sounds.noise(name)?, position, Noise::REACH))
            });
        let mut playing: Vec<_> =
            voices.iter().map(|(id, voice)| (id, voice.gain)).collect();
        for (source, at, reach) in calls.chain(noises) {
            let ear = origin.relative(at).distance(camera.translation);
            let gain = Self::gain(ear.into(), reach);
            if playing.len() >= Self::LIMIT {
                let faintest = playing
                    .iter()
                    .enumerate()
                    .min_by(|(_, (_, a)), (_, (_, b))| a.total_cmp(b));
                let Some((i, &(faintest, least))) = faintest else {
                    continue;
                };
                if least >= gain {
                    continue;
                }
                commands.entity(faintest).despawn();
                playing.swap_remove(i);
            }
            let pitch = 1. + Self::PITCH * fastrand::f32().mul_add(2., -1.);
            let voice = commands.spawn((
                DespawnOnExit(ClientState::Playing),
                Self::builder().at(at).reach(reach).gain(gain).build(),
                AudioPlayer(source.clone()),
                PlaybackSettings::DESPAWN
                    .with_spatial(true)
                    .with_speed(pitch)
                    .with_volume(Self::volume(gain, &settings)),
                Self::place(&origin, &camera, at),
            ));
            playing.push((voice.id(), gain));
        }
    }

    /// Put a sound around the listener in its direction. The gain already holds the distance.
    fn place(
        origin: &RenderOrigin,
        camera: &Transform,
        at: DVec3,
    ) -> Transform {
        let way = origin.relative(at) - camera.translation;
        let way = camera.rotation.inverse() * way;
        // Whatever sounds inside the head comes from everywhere.
        Transform::from_translation(way.normalize_or_zero())
    }

    /// Move all sounds around the head, and hold them during a pause.
    fn follow(
        mut commands: Commands<'_, '_>,
        time: Res<'_, Time>,
        (settings, paused): (Res<'_, Settings>, Res<'_, Paused>),
        origin: Res<'_, RenderOrigin>,
        camera: Single<'_, '_, &Transform, With<WorldCamera>>,
        mut voices: Voices<'_, '_>,
    ) {
        for (entity, mut voice, mut place, sink) in &mut voices {
            let ear = origin.relative(voice.at).distance(camera.translation);
            let gain = Self::gain(ear.into(), voice.reach);
            // Nobody hears smaller steps.
            let moved = (voice.gain - gain).abs() > 1e-3;
            if moved {
                voice.gain = gain;
            }
            let Some(mut sink) = sink else {
                voice.waited += time.delta_secs();
                if voice.waited > Self::PATIENCE {
                    commands.entity(entity).despawn();
                }
                continue;
            };
            place.set_if_neq(Self::place(&origin, &camera, voice.at));
            if moved || settings.is_changed() {
                sink.set_volume(Self::volume(voice.gain, &settings));
            }
            if sink.is_paused() != paused.0 {
                if paused.0 {
                    sink.pause();
                } else {
                    sink.play();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::{ecs::system::RunSystemOnce, time::TimeUpdateStrategy};
    use voxelith_core::BlockRegistry;

    use super::*;

    impl Sounds {
        /// Prepare a listener without any device. No sink ever takes a sound there.
        fn silent_app(volume: f32) -> App {
            let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
            let animals = crate::tests::Harness::pack().animals.clone();
            let mut sources = Assets::default();
            let sounds = Self::load(root, &animals, &mut sources);
            let mut app = App::new();
            app.add_plugins(MinimalPlugins)
                .insert_resource(TimeUpdateStrategy::ManualDuration(
                    Duration::from_millis(250),
                ))
                .insert_resource(Settings::builder().volume(volume).build())
                .insert_resource(sounds)
                .init_resource::<Paused>()
                .init_resource::<RenderOrigin>()
                .add_message::<AnimalCall>()
                .add_message::<WorldNoise>()
                .add_message::<Hum>()
                .add_message::<Thud>()
                .add_message::<Rumble>()
                .add_systems(Update, (Voice::follow, Voice::play).chain());
            app.world_mut().spawn((WorldCamera, Transform::default()));
            app
        }
    }

    /// Every recording of the pack is there, and a broken one only stays silent.
    #[test]
    fn packs_have_all_their_sounds() {
        let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
        let animals = crate::tests::Harness::pack().animals.clone();
        let mut sources = Assets::default();
        let sounds = Sounds::load(root, &animals, &mut sources);
        let noises = [
            Noise::BowShot,
            Noise::ArrowHit,
            Noise::TrapShut,
            Noise::Milking,
            Noise::Shearing,
            Noise::ShieldBlock,
            Noise::AngryBees,
            Noise::LineCast,
            Noise::FishBite,
            Noise::FishLanded,
            Noise::Panning,
            Noise::Hammer,
            Noise::Bell,
            Noise::Pouring,
            Noise::Crushing,
            Noise::Snap,
            Noise::Strip,
            Noise::Chain,
            Noise::Shift,
            Noise::Bellows,
            Noise::Helve,
            Noise::Slag,
            Noise::Pour,
            Noise::Draw,
            Noise::Lid,
            Noise::Grease,
            Noise::Scrape,
            Noise::Quench,
            Noise::Crack,
            Noise::Hopper,
        ];
        let names = noises
            .map(Sounds::file)
            .into_iter()
            .chain([Voice::HUM, Voice::THUD])
            .chain(Rumble::sounds());
        let names: HashSet<_> = names.collect();
        for name in &names {
            assert!(sounds.noise(name).is_some(), "{name}");
        }
        // The calls of animals are not loaded twice.
        assert_eq!(sounds.noises.len(), names.len());
        for (_, def) in animals.iter() {
            for (&call, files) in &def.sounds {
                let known = &sounds.calls[&def.code][&call];
                assert_eq!(known.len(), files.len(), "{} {call:?}", def.code);
            }
        }
        let empty = tempfile::tempdir().unwrap();
        fs::create_dir_all(empty.path().join("base/sounds")).unwrap();
        let whole = fs::read(root.join("base/sounds/bow-shot.ogg")).unwrap();
        // Only the mark of the format, only a part of the headers, and no sound after them.
        for broken in [&b"noise"[..], b"OggS", &whole[..40], &whole[..200]] {
            for name in ["bow-shot", "arrow-hit"] {
                let path = empty.path().join("base/sounds").join(name);
                fs::write(path.with_extension("ogg"), broken).unwrap();
            }
            let sounds = Sounds::load(empty.path(), &animals, &mut sources);
            assert!(sounds.noises.is_empty());
        }
    }

    /// A sound grows louder on the way to it, and none is left once the session ends.
    #[test]
    fn sounds_follow_the_way_to_them() {
        let mut app = Sounds::silent_app(0.8);
        app.world_mut().write_message(WorldNoise {
            noise: Noise::ArrowHit,
            position: DVec3::X * 20.,
        });
        app.update();
        let world = app.world_mut();
        let mut cameras =
            world.query_filtered::<&mut Transform, With<WorldCamera>>();
        cameras.single_mut(world).unwrap().translation.x = 16.;
        app.update();
        let world = app.world_mut();
        let mut voices = world.query::<(&Voice, &DespawnOnExit<ClientState>)>();
        let (voice, scope) = voices.single(world).unwrap();
        assert!((voice.gain - Voice::gain(4., Noise::REACH)).abs() < 1e-6);
        assert_eq!(scope.0, ClientState::Playing);
    }

    /// Sounds fade with the way, and the slider reaches from nothing to everything.
    #[test]
    fn volume_and_distance_scale_sounds() {
        for (distance, reach, gain) in
            [(0., 32., 1.), (16., 32., 0.316), (250., 250., 0.1)]
        {
            assert!((Voice::gain(distance, reach) - gain).abs() < 1e-3);
        }
        for (volume, loudness) in [(0., 0.), (0.5, 0.25), (0.8, 0.64), (1., 1.)]
        {
            assert!((Voice::loudness(volume) - loudness).abs() < 1e-6);
        }
    }

    /// Turning the head moves a sound from one ear to the other.
    #[test]
    fn sounds_keep_their_direction() {
        let origin = RenderOrigin::default();
        let at = DVec3::new(250., 0., 0.);
        for (yaw, expected) in
            [(0_f32, Vec3::X), (180., Vec3::NEG_X), (90., Vec3::Z)]
        {
            let turn = Quat::from_rotation_y(yaw.to_radians());
            let camera = Transform::from_rotation(turn);
            let place = Voice::place(&origin, &camera, at).translation;
            assert!(place.abs_diff_eq(expected, 1e-5), "{yaw}: {place}");
        }
    }

    /// The old sounds count as they are heard from where the player is now.
    #[test]
    fn new_sounds_compete_from_the_present_place() {
        let mut app = Sounds::silent_app(0.8);
        let noise = Noise::ArrowHit;
        for _ in 0..Voice::LIMIT {
            let position = DVec3::ZERO;
            app.world_mut()
                .write_message(WorldNoise { noise, position });
        }
        app.update();
        let world = app.world_mut();
        let mut camera =
            world.query_filtered::<&mut Transform, With<WorldCamera>>();
        camera.single_mut(world).unwrap().translation.x = 0.25;
        let position = DVec3::X * 0.25;
        world.write_message(WorldNoise { noise, position });
        app.update();
        let world = app.world_mut();
        let mut voices = world.query::<&Voice>();
        assert!(voices.iter(world).any(|voice| voice.at == position));
    }

    /// The nearest sounds win over too many others, and none waits for a device forever.
    #[test]
    fn only_the_loudest_sounds_play() {
        for (volume, expected) in [(0.8, Voice::LIMIT), (0., 0)] {
            let mut app = Sounds::silent_app(volume);
            for step in 0..40 {
                // Neither the first nor the last ones are the nearest.
                let distance = f64::from((step * 7) % 40);
                app.world_mut().write_message(WorldNoise {
                    noise: Noise::ArrowHit,
                    position: DVec3::X * distance,
                });
            }
            app.update();
            let gains = |mut voices: Query<'_, '_, &Voice>| {
                voices
                    .iter_mut()
                    .map(|voice| voice.gain)
                    .collect::<Vec<_>>()
            };
            let world = app.world_mut();
            let gains = world.run_system_once(gains).unwrap();
            assert_eq!(gains.len(), expected);
            let edge = Voice::gain(16., Noise::REACH);
            assert!(gains.iter().all(|&gain| gain > edge));
            // The game clock goes on by at most a quarter of a second per frame.
            for _ in 0..6 {
                app.update();
            }
            let world = app.world_mut();
            assert_eq!(world.query::<&Voice>().iter(world).count(), 0);
        }
    }
}
