use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Sound {
    pub id: String,
    pub name: String,
    /// Chemin absolu du fichier copié dans le dossier de sons de l'app.
    pub path: PathBuf,
    /// Raccourci global, ex. "Ctrl+Shift+KeyA" ou "Numpad1".
    pub hotkey: Option<String>,
    /// Volume propre au son, 0.0 – 2.0.
    pub volume: f32,
    pub color: String,
    /// Début et fin du son après découpe, en millisecondes.
    #[serde(default)]
    pub start_ms: u64,
    #[serde(default)]
    pub end_ms: Option<u64>,
    /// Passages enlevés au milieu du son.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cuts: Vec<crate::cuts::Cut>,
    /// Durée et niveau, calculés à l'import (sert à égaliser les volumes).
    #[serde(default)]
    pub analysis: Option<Analysis>,
    /// Onglet dans lequel le son est rangé.
    #[serde(default)]
    pub category: Option<String>,
    /// Rejoue le son en boucle jusqu'à ce qu'on l'arrête.
    #[serde(default)]
    pub looping: bool,
    /// Emoji affiché sur le pad.
    #[serde(default)]
    pub emoji: Option<String>,
    /// Épinglé en haut de la grille.
    #[serde(default)]
    pub favorite: bool,
    /// Pas coupé quand un autre son démarre.
    #[serde(default)]
    pub keep_playing: bool,
    /// Musique de fond : en boucle, jamais coupée, plus bas, et elle baisse
    /// encore quand tu parles.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub background: bool,
    /// Date d'ajout (secondes depuis 1970), pour le tri « ajoutés récemment ».
    /// 0 pour les sons ajoutés avant la 0.11.
    #[serde(default)]
    pub added_at: u64,
    /// Image du son (GIF animé joué pendant le son, ou image choisie).
    #[serde(default)]
    pub image: Option<PathBuf>,
    /// Version fixe de l'image, affichée quand le son ne joue pas.
    #[serde(default)]
    pub image_still: Option<PathBuf>,
    /// D'où vient l'image : « auto » (trouvée toute seule d'après le nom),
    /// « chosen » (choisie à la main, ou celle d'un extrait), « video »
    /// (miniature de la vidéo d'où vient le son). Rien pour les
    /// images d'avant la 4.2, dont on ne sait pas.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_origin: Option<String>,
    /// Paroles entendues dans le son, pour lui chercher une image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heard: Option<Heard>,
    /// Statistiques : nombre de lectures, temps joué, dernière lecture
    /// (secondes depuis 1970, 0 si jamais joué).
    #[serde(default)]
    pub plays: u32,
    #[serde(default)]
    pub played_ms: u64,
    #[serde(default)]
    pub last_played: u64,
    /// Effets de l'éditeur (vitesse, hauteur, écho…), appliqués à la lecture.
    #[serde(default)]
    pub fx: crate::sound_fx::SoundFx,
    /// Niveau du passage réellement joué (découpe et effets compris),
    /// mesuré en arrière-plan. Ignoré s'il ne correspond plus à la découpe.
    #[serde(default)]
    pub segment: Option<SegmentLevel>,
    /// Son venu d'un pack partagé par lien (le lien), mis à jour avec lui.
    #[serde(default)]
    pub pack_link: Option<String>,
    /// Empreinte du fichier, pour le reconnaître dans le pack.
    #[serde(default)]
    pub pack_key: Option<String>,
    /// Son tiré d'une vidéo de l'onglet « Envoyer » : vidéo et passage,
    /// pour ne pas en refaire un deuxième sans le dire.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_origin: Option<String>,
    /// Mot (ou courte phrase) qui lance le son quand tu le dis au micro.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub magic_word: Option<String>,
    /// Son ajouté depuis l'appli du téléphone : son numéro là-bas. Un envoi
    /// répété (coupure, réponse perdue) retrouve ce son au lieu d'en refaire un.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phone_uid: Option<String>,
}

/// Ce que l'appli a entendu dans un son (`listen`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Heard {
    /// Début du passage écouté : s'il a changé, il faut réécouter.
    pub start_ms: u64,
    /// Vide : rien de compréhensible (musique, bruit).
    pub text: String,
}

impl Sound {
    /// Un son tout juste rangé, avec les réglages de départ (volume normal,
    /// joué en entier, sans raccourci ni image).
    pub fn new(id: String, name: String, path: PathBuf, analysis: Analysis) -> Self {
        Self {
            id,
            name,
            path,
            hotkey: None,
            volume: 1.0,
            color: String::new(),
            start_ms: 0,
            end_ms: None,
            cuts: Vec::new(),
            analysis: Some(analysis),
            category: None,
            looping: false,
            emoji: None,
            favorite: false,
            keep_playing: false,
            background: false,
            added_at: 0,
            image: None,
            image_still: None,
            image_origin: None,
            heard: None,
            plays: 0,
            played_ms: 0,
            last_played: 0,
            fx: Default::default(),
            segment: None,
            pack_link: None,
            pack_key: None,
            clip_origin: None,
            magic_word: None,
            phone_uid: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Analysis {
    pub duration_ms: u64,
    pub peak: f32,
    pub rms: f32,
    /// Niveau moyen des passages audibles seulement (silences ignorés).
    /// 0 pour les sons analysés avant la 0.9.4 : recalculé au lancement.
    #[serde(default)]
    pub loudness: f32,
    /// Volume ressenti (EBU R128, en LUFS) : moyenne, pic sur 400 ms et pic
    /// sur 3 s. 0 pour les sons analysés avant la 0.12 : recalculé au lancement.
    #[serde(default)]
    pub lufs: f32,
    #[serde(default)]
    pub max_momentary: f32,
    #[serde(default)]
    pub max_short: f32,
    /// Mesuré sur le repli mono envoyé à Discord (depuis la 1.5). Les
    /// mesures plus anciennes sont refaites au lancement.
    #[serde(default)]
    pub mono_fold: bool,
}

/// Découpe et effets pour lesquels un niveau a été mesuré.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SegmentKey {
    pub start_ms: u64,
    pub end_ms: Option<u64>,
    pub fx: crate::sound_fx::SoundFx,
    /// Empreinte des passages enlevés (0 : aucun).
    #[serde(default)]
    pub cuts: u64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct SegmentLevel {
    pub key: SegmentKey,
    pub analysis: Analysis,
}

impl Sound {
    /// `None` quand le son est joué en entier et sans effet : la mesure du
    /// fichier suffit.
    pub fn segment_key(&self) -> Option<SegmentKey> {
        if self.start_ms == 0 && self.end_ms.is_none() && self.fx.is_neutral() && self.cuts.is_empty() {
            return None;
        }
        Some(SegmentKey { start_ms: self.start_ms, end_ms: self.end_ms, fx: self.fx, cuts: crate::cuts::fingerprint(&self.cuts) })
    }

    /// Le passage découpé n'a pas encore de mesure à jour.
    pub fn needs_segment(&self) -> bool {
        self.segment_key().is_some_and(|k| self.segment.is_none_or(|s| s.key != k || !s.analysis.mono_fold))
    }

    /// Mesure à utiliser pour le volume : celle du passage joué si elle est
    /// à jour, sinon celle du fichier entier.
    fn level(&self) -> Option<Analysis> {
        match (self.segment_key(), &self.segment) {
            (Some(k), Some(seg)) if seg.key == k => Some(seg.analysis),
            _ => self.analysis,
        }
    }

    /// Durée jouée, découpe comprise.
    pub fn play_duration_ms(&self) -> Option<u64> {
        let total = self.analysis?.duration_ms;
        let end = self.end_ms.unwrap_or(total).min(total);
        let removed = crate::cuts::removed_ms(&self.cuts, self.start_ms, Some(end));
        Some(self.fx.output_ms(end.saturating_sub(self.start_ms).saturating_sub(removed), self.looping))
    }

    /// Gain qui amène le son à un volume ressenti commun sans saturer.
    ///
    /// Le volume est mesuré comme à la télé (EBU R128, en LUFS) et visé
    /// sous une voix dans Discord : `target` LUFS en moyenne (-28 par
    /// défaut), sans dépasser `target + 5` sur 3 s ni `target + 8` sur
    /// 400 ms. Ces deux plafonds calment les cris et explosions qui partent
    /// d'un coup après un début calme.
    pub fn normalize_gain(&self, target: f32) -> f32 {
        let target_lufs = target.clamp(-40.0, -14.0);
        let max_short = target_lufs + 5.0;
        let max_momentary = target_lufs + 8.0;
        // Marge sous 0 dBFS pour les pics entre deux échantillons.
        const PEAK_CEILING: f32 = 0.89;
        match self.level() {
            Some(a) if a.peak > 0.0001 => {
                let gain = if a.lufs < 0.0 {
                    let db = (target_lufs - a.lufs)
                        .min(max_short - a.max_short)
                        .min(max_momentary - a.max_momentary);
                    10f32.powf(db / 20.0)
                } else {
                    let level = if a.loudness > 0.0001 { a.loudness } else { a.rms };
                    if level <= 0.0001 {
                        return 1.0;
                    }
                    // Ancienne mesure : RMS ≈ LUFS pour un son moyen.
                    10f32.powf((target_lufs + 0.7) / 20.0) / level
                };
                gain.min(PEAK_CEILING / a.peak).clamp(0.03, 2.0)
            }
            _ => 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceEffect {
    #[default]
    None,
    Robot,
    High,
    Low,
    Echo,
}

/// Couleur de la voix (égaliseur du micro).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceEq {
    /// Aucune correction.
    #[default]
    Natural,
    /// Plus de corps, aigus adoucis : pour un micro trop brillant.
    Warm,
    /// Moins de « boue », plus de présence : pour un micro sourd.
    Clear,
    /// Calculé par le test de voix pour rapprocher ton micro d'une voix
    /// équilibrée (voir `MicCalibration::eq_db`).
    Custom,
}

/// Mesures du test de voix, en dBFS : de quoi régler le micro dès le
/// premier mot au lieu de l'apprendre pendant les premières secondes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MicCalibration {
    /// Bruit de fond de la pièce.
    pub noise_db: f32,
    /// Niveau moyen de ta voix.
    pub speech_db: f32,
    /// Corrections de l'égaliseur sur mesure, en dB, pour chaque bande de
    /// `denoise::EQ_BANDS_HZ`.
    #[serde(default)]
    pub eq_db: [f32; 6],
}

/// Niveau habituel de ta voix, appris en t'écoutant et gardé d'un lancement
/// à l'autre : le micro est bien réglé dès le premier mot, même sans test
/// de voix. Il ne vaut que pour le micro où il a été mesuré.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MicLearned {
    pub device: Option<String>,
    /// En dBFS.
    pub speech_db: f32,
}

/// Que faire des voix lointaines (télé, quelqu'un d'autre dans la pièce)
/// quand le micro se coupe tout seul.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FarVoices {
    /// Toute voix assez forte ouvre le micro.
    Off,
    /// Les voix nettement plus faibles que la tienne ne l'ouvrent pas.
    #[default]
    Normal,
    /// Plus sévère : pour une télé proche. Parler très bas ne l'ouvre plus.
    Strict,
}

/// Réglages de Windows changés par « Régler Discord pour moi ».
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct DiscordUndo {
    /// Identifiant Windows de l'ancien micro par défaut.
    pub default_capture: Option<String>,
    /// Ancienne valeur de « Quand Windows détecte une communication » (absente = None).
    pub ducking: Option<u32>,
}

/// « Tout préparer » commencé : ce qu'il faut pour finir, même après un
/// redémarrage. L'installeur de VB-Cable peut prendre la place du casque et
/// du micro par défaut de Windows : on les note avant.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SetupResume {
    /// Vrai micro par défaut (identifiant Windows et nom).
    pub mic_id: Option<String>,
    pub mic_name: Option<String>,
    /// Identifiant Windows du casque par défaut.
    pub output_id: Option<String>,
    /// VB-Cable vient d'être installé : rouvrir l'assistant au prochain lancement.
    pub reopen: bool,
}

/// Un son qui partira tout seul à une heure donnée (une seule fois).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Scheduled {
    pub id: String,
    pub sound_id: String,
    /// Heure de départ, en millisecondes depuis le 1er janvier 1970 (UTC).
    pub at_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Sortie où tu t'entends (casque). None = périphérique par défaut.
    pub monitor_device: Option<String>,
    /// Sortie vers Discord (le câble virtuel, ex. "CABLE Input").
    pub virtual_device: Option<String>,
    /// Ton vrai micro, renvoyé dans le câble virtuel avec les sons.
    pub mic_device: Option<String>,
    pub mic_enabled: bool,
    pub mic_volume: f32,
    /// Volume des sons envoyés à Discord.
    pub master_volume: f32,
    /// Volume des sons dans ton casque.
    pub monitor_volume: f32,
    /// Un nouveau son coupe ceux en cours.
    pub stop_previous: bool,
    pub stop_hotkey: Option<String>,
    pub setup_done: bool,
    /// Égalise le volume des sons entre eux.
    pub normalize: bool,
    /// Volume ressenti visé par l'égalisation, en LUFS (-31, -28 ou -25).
    pub loudness_target: f32,
    pub launch_at_startup: bool,
    /// Fermer la fenêtre garde l'app près de l'horloge (les raccourcis restent actifs).
    pub close_to_tray: bool,
    /// Enlève clavier, souris et bruits de fond du micro (pas des sons).
    pub noise_suppression: bool,
    /// Réduction de bruit par IA (DeepFilterNet) plutôt que RNNoise.
    pub strong_denoise: bool,
    /// Coupe le micro quand tu ne parles pas.
    pub voice_gate: bool,
    /// Sensibilité automatique du micro, comme Discord.
    pub gate_auto: bool,
    /// Probabilité de voix (0–1) en dessous de laquelle le micro est coupé.
    pub gate_threshold: f32,
    /// Volume de voix automatique : voix douce remontée, cris adoucis.
    pub voice_leveler: bool,
    pub voice_eq: VoiceEq,
    pub mic_calibration: Option<MicCalibration>,
    pub far_voices: FarVoices,
    /// Tenu à jour par l'app elle-même.
    pub mic_learned: Option<MicLearned>,
    /// Raccourci qui coupe / rallume ton micro (les sons passent toujours).
    pub mute_hotkey: Option<String>,
    /// Raccourci qui joue un son au hasard.
    pub random_hotkey: Option<String>,
    pub voice_effect: VoiceEffect,
    /// Clé personnelle de l'API Freesound (gratuite), pour la recherche en ligne.
    pub freesound_key: Option<String>,
    /// Clé GIPHY (gratuite) pour illustrer les sons avec des images de memes.
    pub giphy_key: Option<String>,
    /// Page web sur le réseau local pour jouer les sons depuis un téléphone.
    pub phone_enabled: bool,
    pub phone_port: u16,
    /// Code secret dans l'adresse de la page du téléphone.
    pub phone_token: String,
    /// Mode Surprise : sons qui peuvent sortir (vide = tous les sons).
    pub surprise_sounds: Vec<String>,
    /// Mode Surprise : attente entre deux sons, en minutes (tirée au hasard entre les deux).
    pub surprise_min_minutes: u32,
    pub surprise_max_minutes: u32,
    /// Sons programmés : chacun part tout seul une fois, à l'heure choisie.
    pub scheduled: Vec<Scheduled>,
    /// « Régler Discord pour moi » : ce qu'il y avait avant, pour tout remettre.
    pub discord_undo: Option<DiscordUndo>,
    /// « Tout préparer » en attente du câble (souvent : d'un redémarrage).
    pub setup_resume: Option<SetupResume>,
    /// Garder les 30 dernières secondes pour « Rejouer ».
    pub replay_enabled: bool,
    /// Raccourci qui fait un son des 30 dernières secondes.
    pub replay_hotkey: Option<String>,
    /// Bip de censure : tant que la touche est tenue, ta voix est remplacée
    /// par un bip dans Discord.
    pub bleep_hotkey: Option<String>,
    /// « Partager une appli » (Spotify…) : volume de la voie « Musique »
    /// dans le câble. Le partage lui-même est coupé à chaque démarrage.
    pub app_share_volume: f32,
    /// Niveau automatique : la musique arrive au même niveau dans Discord,
    /// que l'appli partagée soit réglée fort ou tout bas.
    pub app_share_auto_level: bool,
    /// La musique baisse quand tu parles…
    pub app_share_duck_voice: bool,
    /// …et pendant qu'un son de la soundboard joue.
    pub app_share_duck_sound: bool,
    /// De combien (dB), en combien de temps elle descend et remonte.
    pub app_share_duck_db: f32,
    pub app_share_attack_ms: u32,
    pub app_share_release_ms: u32,
    /// Raccourci qui coupe le partage tout de suite (actif seulement
    /// pendant un partage : il ne prend la touche à personne sinon).
    pub app_share_hotkey: Option<String>,
    /// Le rappel (usage personnel, Discord compresse le son) a été montré.
    pub app_share_notice_seen: bool,
    /// Quand un jeu en plein écran est devant, les raccourcis ne lancent
    /// rien et laissent la touche au jeu.
    pub keys_free_in_games: bool,
    /// Son joué tout seul quand tu rejoins un salon vocal Discord (id du son).
    pub arrival_sound: Option<String>,
    /// Mot magique : écouter le micro pour lancer les sons qui ont un mot
    /// magique. Éteint par défaut.
    pub magic_words: bool,
    /// Écouter les paroles des sons (sur le PC) pour leur trouver une image
    /// quand leur nom ne suffit pas. Éteint par défaut : 190 Mo à télécharger.
    pub listen_for_images: bool,
    /// Baisser les sons quand un pote parle dans Discord.
    pub duck_enabled: bool,
    /// Volume des sons pendant qu'un pote parle (0,1–0,8).
    pub duck_level: f32,
    /// Code du salon entre potes (vide : pas de salon).
    pub room_code: String,
    /// Ton nom dans le salon.
    pub room_name: String,
    /// Identifiant de cette app dans les salons (fixe).
    pub room_id: String,
    /// Les potes du salon peuvent jouer des sons chez toi.
    pub room_accept: bool,
    /// Extraits des potes sur mon écran : "off", "ask" (demander) ou "auto".
    pub clips_mode: String,
    /// Où s'affichent les extraits reçus : "bas-droite" (par défaut),
    /// "bas-milieu", "bas-gauche", "haut-droite", "haut-milieu", "haut-gauche".
    pub clips_place: String,
    /// Taille des extraits reçus : "petite", "normale", "grande", "tres-grande".
    pub clips_size: String,
    /// Potes bloqués : leurs sons et extraits sont ignorés.
    pub room_blocked: Vec<BlockedFriend>,
    /// Volume choisi pour chaque pote (sons et extraits qu'il envoie chez
    /// toi) ; absent : 100 %.
    pub friend_volumes: Vec<FriendVolume>,
    /// Packs de potes suivis par lien.
    pub subscriptions: Vec<Subscription>,
    /// Onglets que tu partages par lien.
    pub published: Vec<Published>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct BlockedFriend {
    pub id: String,
    /// Nom au moment du blocage (pour la liste des réglages).
    pub name: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct FriendVolume {
    pub id: String,
    /// Nom au moment du réglage (pour la liste quand il n'est pas en ligne).
    pub name: String,
    /// 0 à 1,5 (1 : comme il l'envoie).
    pub volume: f32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Subscription {
    pub url: String,
    /// Onglet où arrivent les sons.
    pub name: String,
    /// Empreinte du dernier pack lu (rien à faire s'il n'a pas changé).
    pub last_hash: String,
    /// Dernière vérification (secondes depuis 1970).
    pub last_check: u64,
    pub error: Option<String>,
    /// En-têtes `ETag` et `Last-Modified` du dernier pack lu (voir
    /// `share::Validators`).
    pub etag: String,
    pub modified: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Published {
    pub category: String,
    /// Fichier .zip tenu à jour, dans un dossier synchronisé.
    pub path: PathBuf,
    /// Empreinte du contenu écrit la dernière fois.
    pub signature: String,
    pub error: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            monitor_device: None,
            virtual_device: None,
            mic_device: None,
            mic_enabled: true,
            mic_volume: 1.0,
            master_volume: 0.8,
            monitor_volume: 0.6,
            stop_previous: false,
            stop_hotkey: Some("Pause".into()),
            setup_done: false,
            normalize: true,
            loudness_target: -28.0,
            launch_at_startup: false,
            close_to_tray: true,
            noise_suppression: true,
            strong_denoise: true,
            voice_gate: true,
            gate_auto: true,
            gate_threshold: 0.6,
            voice_leveler: true,
            voice_eq: VoiceEq::Natural,
            mic_calibration: None,
            far_voices: FarVoices::Normal,
            mic_learned: None,
            mute_hotkey: None,
            random_hotkey: None,
            voice_effect: VoiceEffect::None,
            freesound_key: None,
            giphy_key: None,
            phone_enabled: false,
            phone_port: 7878,
            phone_token: String::new(),
            surprise_sounds: Vec::new(),
            surprise_min_minutes: 10,
            surprise_max_minutes: 60,
            scheduled: Vec::new(),
            discord_undo: None,
            setup_resume: None,
            replay_enabled: true,
            replay_hotkey: None,
            bleep_hotkey: None,
            app_share_volume: 0.6,
            app_share_auto_level: true,
            app_share_duck_voice: true,
            app_share_duck_sound: false,
            app_share_duck_db: 12.0,
            app_share_attack_ms: 100,
            app_share_release_ms: 600,
            // Pas Ctrl+Maj+M : c'est « Couper le micro » dans Discord.
            app_share_hotkey: Some("Ctrl+Alt+KeyM".into()),
            app_share_notice_seen: false,
            keys_free_in_games: false,
            arrival_sound: None,
            magic_words: false,
            listen_for_images: false,
            duck_enabled: false,
            duck_level: 0.35,
            room_code: String::new(),
            room_name: String::new(),
            room_id: String::new(),
            room_accept: true,
            clips_mode: "ask".into(),
            clips_place: "bas-droite".into(),
            clips_size: "normale".into(),
            room_blocked: Vec::new(),
            friend_volumes: Vec::new(),
            subscriptions: Vec::new(),
            published: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub sounds: Vec<Sound>,
    pub settings: Settings,
    /// Ordre des onglets choisi à la main ; garde aussi les onglets encore vides.
    pub categories: Vec<String>,
    /// Emoji et couleur de chaque onglet, par nom.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub tab_styles: std::collections::BTreeMap<String, TabStyle>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct TabStyle {
    pub emoji: Option<String>,
    /// « #rrggbb ».
    pub color: Option<String>,
}

impl Config {
    /// Retire ce raccourci à tous les sons, sauf `keep` (« Le donner à ce son »).
    pub fn free_sound_hotkey(&mut self, hotkey: &str, keep: Option<&str>) {
        for s in self.sounds.iter_mut().filter(|s| Some(s.id.as_str()) != keep) {
            if s.hotkey.as_deref() == Some(hotkey) {
                s.hotkey = None;
            }
        }
    }

    /// Retire ce raccourci aux actions des réglages (tout arrêter, micro…).
    pub fn free_setting_hotkey(&mut self, hotkey: &str) {
        let s = &mut self.settings;
        for slot in [
            &mut s.stop_hotkey,
            &mut s.mute_hotkey,
            &mut s.random_hotkey,
            &mut s.replay_hotkey,
            &mut s.bleep_hotkey,
            &mut s.app_share_hotkey,
        ] {
            if slot.as_deref() == Some(hotkey) {
                *slot = None;
            }
        }
    }

    /// Un onglet renommé garde son emoji et sa couleur ; regroupé avec un
    /// autre, c'est l'habillage de cet autre qui reste. Sans nouveau nom
    /// (onglet supprimé), l'habillage est oublié.
    pub fn move_tab_style(&mut self, old: &str, new: Option<&str>) {
        if new == Some(old) {
            return;
        }
        if let (Some(style), Some(new)) = (self.tab_styles.remove(old), new) {
            self.tab_styles.entry(new.to_string()).or_insert(style);
        }
    }

    /// Lit la config. Si le fichier est abîmé, il est mis de côté
    /// (`config.corrupt.json`) et la sauvegarde `config.json.bak` est
    /// reprise : la soundboard n'est jamais remplacée par une vide.
    /// Renvoie aussi un message à afficher quand une réparation a eu lieu.
    pub fn load(path: &Path) -> (Self, Option<String>) {
        let backup = backup_path(path);
        let read = |p: &Path| -> Option<Result<Self, ()>> {
            let text = read_patiently(p)?;
            Some(serde_json::from_str(&text).map_err(|_| ()))
        };
        match read(path) {
            Some(Ok(config)) => {
                // Bonne config : on la garde comme sauvegarde de secours,
                // une fois par lancement.
                let _ = fs::copy(path, &backup);
                (config, None)
            }
            broken => {
                if broken.is_some() {
                    let _ = fs::rename(path, path.with_extension("corrupt.json"));
                }
                match read(&backup) {
                    Some(Ok(config)) => {
                        let _ = config.save(path);
                        let msg = if broken.is_some() {
                            "le fichier des réglages était abîmé, la dernière sauvegarde a été restaurée."
                        } else {
                            "le fichier des réglages avait disparu, la dernière sauvegarde a été restaurée."
                        };
                        (config, Some(msg.into()))
                    }
                    _ if broken.is_some() => (
                        Self::default(),
                        Some("le fichier des réglages était abîmé et aucune sauvegarde n'existe. Il a été mis de côté (config.corrupt.json).".into()),
                    ),
                    _ => (Self::default(), None),
                }
            }
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        write_atomic(path, &serde_json::to_string_pretty(self).map_err(|e| e.to_string())?)
    }
}

/// Écriture atomique d'un .json : un crash en plein milieu n'abîme rien.
pub fn write_atomic(path: &Path, json: &str) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("json.tmp");
    // Sur le disque pour de bon avant de remplacer l'ancien : après une
    // coupure de courant, le fichier pouvait se retrouver rempli de vide.
    fs::File::create(&tmp)
        .and_then(|mut f| f.write_all(json.as_bytes()).and_then(|()| f.sync_all()))
        .map_err(|e| e.to_string())?;
    // Sous Windows, un antivirus ou l'indexation peut tenir le fichier
    // ouvert un court instant : le remplacement échoue alors (« accès
    // refusé »). Sans nouvel essai, le son ajouté n'était pas enregistré
    // et disparaissait au lancement suivant.
    let Err(err) = patiently(&[20, 50, 100, 200, 400], || fs::rename(&tmp, path)) else {
        return Ok(());
    };
    // Dernier recours : écrire par-dessus (moins sûr, mais rien n'est perdu).
    if fs::copy(&tmp, path).is_ok() {
        let _ = fs::remove_file(&tmp);
        return Ok(());
    }
    Err(err.to_string())
}

/// Écrit un fichier choisi par la personne (sauvegarde, pack) à côté, puis le
/// met à sa place une fois complet : un disque plein ou un son illisible en
/// cours de route ne détruit plus le fichier d'avant.
pub fn write_whole<T>(dest: &Path, fill: impl FnOnce(fs::File) -> Result<T, String>) -> Result<T, String> {
    let mut name = dest.file_name().ok_or("nom de fichier manquant")?.to_os_string();
    name.push(".part");
    let tmp = dest.with_file_name(name);
    let done = fs::File::create(&tmp)
        .map_err(|e| e.to_string())
        .and_then(fill)
        .and_then(|v| patiently(&[50, 100, 200, 400], || fs::rename(&tmp, dest)).map(|()| v).map_err(|e| e.to_string()));
    if done.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    done
}

/// Le fichier des réglages. Une photo prise avant une autre ne la remplace
/// jamais, même si elle arrive au disque après.
#[derive(Default)]
pub struct ConfigFile(std::sync::Mutex<u64>);

impl ConfigFile {
    pub fn write(&self, path: &Path, rev: u64, config: &Config) -> Result<(), String> {
        let mut written = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if rev <= *written {
            return Ok(());
        }
        config.save(path)?;
        *written = rev;
        Ok(())
    }
}

/// Lit un fichier présent mais bloqué un instant (antivirus au démarrage de
/// Windows) en réessayant : sinon il passait pour disparu, la sauvegarde de
/// secours (plus ancienne) le remplaçait et les derniers sons ajoutés étaient
/// perdus.
pub fn read_patiently(p: &Path) -> Option<String> {
    let read = || match fs::read_to_string(p) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    };
    patiently(&[50, 100, 200, 400, 800, 1500], read).ok().flatten()
}

/// Un fichier que Windows tient ouvert un court instant (antivirus,
/// indexation, moteur audio qui n'a pas encore lâché un son) : on essaie
/// tout de suite, puis après chaque attente de `waits_ms`. Rend le premier
/// succès, ou la dernière erreur.
pub fn patiently<T, E>(waits_ms: &[u64], mut op: impl FnMut() -> Result<T, E>) -> Result<T, E> {
    let mut res = op();
    for &ms in waits_ms {
        if res.is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(ms));
        res = op();
    }
    res
}

fn backup_path(path: &Path) -> PathBuf {
    path.with_extension("json.bak")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busy_files_are_retried_then_the_last_error_is_kept() {
        let mut tries = 0;
        let ok: Result<u32, String> = patiently(&[0, 0, 0], || {
            tries += 1;
            if tries < 3 { Err(format!("occupé {tries}")) } else { Ok(tries) }
        });
        assert_eq!(ok, Ok(3));
        let mut tries = 0;
        let err: Result<(), String> = patiently(&[0, 0], || {
            tries += 1;
            Err(format!("occupé {tries}"))
        });
        assert_eq!(err, Err("occupé 3".into()), "un essai tout de suite, puis un après chaque attente");
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sb-config-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn an_older_copy_of_the_settings_never_replaces_a_newer_one() {
        let path = temp_dir("ordre").join("config.json");
        let (file, old) = (ConfigFile::default(), one_sound());
        let mut new = old.clone();
        new.sounds[0].plays = 7;
        file.write(&path, 2, &new).unwrap();
        // Les compteurs notés avant, écrits plus tard.
        file.write(&path, 1, &old).unwrap();
        assert_eq!(Config::load(&path).0.sounds[0].plays, 7);
    }

    #[test]
    fn a_failed_export_keeps_the_previous_file() {
        let dir = temp_dir("export");
        let dest = dir.join("sauvegarde.zip");
        fs::write(&dest, b"la bonne").unwrap();
        let res: Result<(), String> = write_whole(&dest, |mut f| {
            f.write_all(b"debut").unwrap();
            Err("disque plein".into())
        });
        assert_eq!(res, Err("disque plein".into()));
        assert_eq!(fs::read(&dest).unwrap(), b"la bonne");
        write_whole(&dest, |mut f| f.write_all(b"neuve").map_err(|e| e.to_string())).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"neuve");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "rien ne traîne");
    }

    fn one_sound() -> Config {
        let mut c: Config = serde_json::from_str(
            r##"{"sounds":[{"id":"a","name":"Pouet","path":"x.mp3","hotkey":null,"volume":1.0,"color":"#fff"}]}"##,
        )
        .unwrap();
        c.settings.master_volume = 0.5;
        c
    }

    #[test]
    fn a_hotkey_can_be_taken_from_a_sound_or_a_setting() {
        let mut c = one_sound();
        c.sounds.push(Sound { id: "b".into(), ..c.sounds[0].clone() });
        for s in &mut c.sounds {
            s.hotkey = Some("F5".into());
        }
        c.settings.mute_hotkey = Some("F5".into());
        c.free_sound_hotkey("F5", Some("b"));
        c.free_setting_hotkey("F5");
        assert_eq!(c.sounds[0].hotkey, None);
        assert_eq!(c.sounds[1].hotkey.as_deref(), Some("F5"));
        assert_eq!(c.settings.mute_hotkey, None);
        assert_eq!(c.settings.stop_hotkey.as_deref(), Some("Pause"), "les autres raccourcis restent");
    }

    #[test]
    fn a_renamed_tab_keeps_its_look() {
        let look = |e: &str| TabStyle { emoji: Some(e.into()), color: None };
        let mut c = Config::default();
        c.tab_styles.insert("Memes".into(), look("😂"));
        c.tab_styles.insert("Jeux".into(), look("🎮"));
        c.move_tab_style("Memes", Some("Mèmes"));
        assert_eq!(c.tab_styles.get("Mèmes"), Some(&look("😂")));
        c.move_tab_style("Mèmes", Some("Jeux"));
        assert_eq!(c.tab_styles.len(), 1);
        assert_eq!(c.tab_styles.get("Jeux"), Some(&look("🎮")), "regroupé : l'onglet d'arrivée garde le sien");
        c.move_tab_style("Jeux", None);
        assert!(c.tab_styles.is_empty());
        // Une config d'avant n'a pas ces champs.
        let old: Config = serde_json::from_str(r#"{"sounds":[],"settings":{}}"#).unwrap();
        assert!(old.tab_styles.is_empty() && old.settings.friend_volumes.is_empty());
    }

    #[test]
    fn corrupt_config_restores_backup() {
        let dir = temp_dir("corrupt");
        let path = dir.join("config.json");
        one_sound().save(&path).unwrap();
        // Premier lancement : la sauvegarde est faite.
        let (c, note) = Config::load(&path);
        assert_eq!(c.sounds.len(), 1);
        assert!(note.is_none());
        // Fichier abîmé : on retrouve les sons et l'original est mis de côté.
        fs::write(&path, "{ pas du json").unwrap();
        let (c, note) = Config::load(&path);
        assert_eq!(c.sounds.len(), 1);
        assert!(note.is_some());
        assert!(dir.join("config.corrupt.json").exists());
        assert_eq!(Config::load(&path).0.sounds.len(), 1);
    }

    #[test]
    fn corrupt_config_without_backup_is_kept_aside() {
        let dir = temp_dir("nobackup");
        let path = dir.join("config.json");
        fs::write(&path, "{ pas du json").unwrap();
        let (c, note) = Config::load(&path);
        assert!(c.sounds.is_empty());
        assert!(note.is_some());
        assert!(dir.join("config.corrupt.json").exists());
    }

    #[test]
    fn first_launch_is_silent() {
        let dir = temp_dir("first");
        let (c, note) = Config::load(&dir.join("config.json"));
        assert!(c.sounds.is_empty());
        assert!(note.is_none());
    }
}
