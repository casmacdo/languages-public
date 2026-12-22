use super::*;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};

#[derive(Deserialize)]
struct GlossaryDefineBody {
    word: String,
    #[serde(default)]
    context: Option<String>,
}

const GLOSSARY_CACHE_PREFIX: &str = "ai_fr_v3:";

fn cached_model<'a>(source: &'a str, digest: &str) -> Option<&'a str> {
    let (model, saved) = source
        .strip_prefix(GLOSSARY_CACHE_PREFIX)?
        .rsplit_once('#')?;
    (saved == digest && !model.trim().is_empty()).then_some(model)
}

pub(super) fn normalize_glossary_lemma(raw: &str) -> String {
    let trimmed = raw
        .trim()
        .trim_matches(|c: char| !c.is_alphanumeric() && c != '\'' && c != '\u{2019}' && c != '-');
    let lower = trimmed.to_lowercase().replace('\u{2019}', "'");
    for prefix in [
        "l'", "d'", "s'", "j'", "n'", "m'", "t'", "c'", "qu'", "jusqu'", "lorsqu'",
    ] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            if rest.chars().count() >= 2 {
                return rest.to_string();
            }
        }
    }
    lower
}

pub(super) fn builtin_french_glossary(
    lemma: &str,
) -> Option<(
    &'static str,
    &'static str,
    &'static str,
    Option<&'static str>,
)> {
    // Returns (pos, definition_fr, example_fr, quebec_note) — strictly French-only.
    let entry = match lemma {
        "babillard" | "babillards" => (
            "nom masculin",
            "Tableau affiché dans un lieu public ou une école pour montrer des annonces et des messages.",
            "J'ai vu l'annonce du cours sur le babillard du centre.",
            Some("Très courant au Québec (en France : panneau d'affichage)."),
        ),
        "centre" => (
            "nom masculin",
            "Lieu ou établissement qui regroupe des activités ou des services (centre sportif, centre communautaire, centre d'études).",
            "J'ai rendez-vous au centre Sainte-Marie avant le 2 septembre.",
            Some("Dans « Centre Sainte-Marie », c'est le nom d'un établissement."),
        ),
        "tuque" | "tuques" => (
            "nom féminin",
            "Chapeau chaud en laine ou en tricot qu'on porte sur la tête en hiver.",
            "Mets ta tuque, il fait froid ce matin.",
            Some("Usage courant au Québec (en France : bonnet)."),
        ),
        "dépanneur" | "depanneur" | "dépanneurs" => (
            "nom masculin",
            "Petit commerce de quartier ouvert tard où on achète des produits de base (lait, pain, collations).",
            "Je passe au dépanneur acheter du lait.",
            Some("Usage courant au Québec."),
        ),
        "chandail" | "chandails" => (
            "nom masculin",
            "Vêtement qu'on porte sur le haut du corps (pull, tricot ou t-shirt selon le contexte).",
            "Il porte un chandail chaud pour sortir.",
            Some("Au Québec, désigne souvent un pull ou un haut à manches."),
        ),
        "courriel" | "courriels" => (
            "nom masculin",
            "Message envoyé par voie électronique sur Internet.",
            "Je vous envoie les détails par courriel.",
            Some("Terme officiel au Québec (préféré à « e-mail »)."),
        ),
        "cellulaire" | "cellulaires" => (
            "nom masculin",
            "Téléphone portable qu'on transporte partout avec soi.",
            "Merci d'éteindre votre cellulaire en classe.",
            Some("Usage courant au Québec (en France : téléphone portable)."),
        ),
        "déjeuner" | "dejeuner" => (
            "nom / verbe",
            "Premier repas de la journée, pris le matin (au Québec).",
            "On déjeune ensemble à huit heures dimanche ?",
            Some("Au Québec : déjeuner (matin), dîner (midi), souper (soir)."),
        ),
        "dîner" | "diner" => (
            "nom / verbe",
            "Repas du midi au Québec (ou du soir en France).",
            "J'apporte mon dîner au travail.",
            Some("Au Québec, le dîner est le repas du midi."),
        ),
        "souper" => (
            "nom / verbe",
            "Repas du soir au Québec.",
            "Nous invitons des amis à souper vendredi.",
            Some("Usage courant au Québec (en France : dîner)."),
        ),
        "fin de semaine" => (
            "nom féminin",
            "Les deux jours de congé à la fin de la semaine : le samedi et le dimanche.",
            "Qu'est-ce que tu fais en fin de semaine ?",
            Some("Expression préférée au Québec (plutôt que « week-end »)."),
        ),
        "horaire" | "horaires" => (
            "nom masculin",
            "Liste ou tableau des jours et des heures d'une activité, d'un cours ou d'un travail.",
            "Consulte l'horaire des cours avant de t'inscrire.",
            None,
        ),
        "renseignement" | "renseignements" => (
            "nom masculin",
            "Information précise donnée ou demandée sur un sujet, un service ou un lieu.",
            "Je cherche des renseignements sur le cours de français.",
            None,
        ),
        "formulaire" | "formulaires" => (
            "nom masculin",
            "Document papier ou numérique avec des cases à remplir pour faire une demande.",
            "Remplissez ce formulaire d'inscription avant vendredi.",
            None,
        ),
        "secrétariat" | "secretariat" => (
            "nom masculin",
            "Bureau administratif où on accueille les gens et gère les dossiers d'un établissement.",
            "La cafétéria est juste à côté du secrétariat.",
            None,
        ),
        "corridor" | "corridors" => (
            "nom masculin",
            "Passage long et étroit qui relie plusieurs pièces dans un bâtiment.",
            "Continuez tout droit jusqu'au bout du corridor.",
            Some("Très courant au Québec (aussi : couloir)."),
        ),
        "stationnement" | "stationnements" => (
            "nom masculin",
            "Espace réservé pour garer des véhicules.",
            "Le stationnement des visiteurs est derrière l'édifice.",
            Some("Terme officiel au Québec (plutôt que « parking »)."),
        ),
        "magasiner" | "magasine" | "magasines" => (
            "verbe",
            "Aller dans les boutiques pour regarder ou acheter des articles.",
            "Elle magasine des meubles pour son nouvel appartement.",
            Some("Usage courant au Québec (en France : faire les magasins)."),
        ),
        "épicerie" | "epicerie" => (
            "nom féminin",
            "Magasin où on achète de la nourriture et des produits ménagers, ou les achats eux-mêmes.",
            "Je vais faire l'épicerie après le travail.",
            Some("Au Québec, « faire l'épicerie » signifie faire les courses alimentaires."),
        ),
        "circulaire" | "circulaires" => (
            "nom féminin",
            "Cahier publicitaire qui présente les rabais de la semaine dans un commerce.",
            "On regarde la circulaire pour comparer les prix.",
            Some("Très courant au Québec pour les rabais d'épicerie."),
        ),
        "rabais" | "spécial" | "special" => (
            "nom masculin",
            "Réduction temporaire sur le prix habituel d'un article.",
            "Les pommes du Québec sont en rabais cette semaine.",
            Some("Au Québec, on dit aussi familièrement « en spécial »."),
        ),
        "cégep" | "cegep" => (
            "nom masculin",
            "Établissement d'enseignement supérieur québécois entre l'école secondaire et l'université.",
            "Il suit un programme technique au cégep.",
            Some("Système scolaire propre au Québec."),
        ),
        "tantôt" | "tantot" => (
            "adverbe",
            "Plus tôt aujourd'hui ou plus tard dans la journée, dans quelques heures.",
            "On se reparle tantôt après la réunion.",
            Some("Très courant au Québec (« à tantôt ! »)."),
        ),
        "bienvenue" => (
            "interjection / nom",
            "Formule de politesse pour accueillir quelqu'un — et au Québec, pour répondre à « merci ».",
            "— Merci beaucoup ! — Bienvenue !",
            Some("Au Québec, « Bienvenue ! » s'emploie aussi pour dire « De rien »."),
        ),
        "breuvage" | "breuvages" => (
            "nom masculin",
            "Boisson chaude ou froide servie lors d'un repas.",
            "Voulez-vous un breuvage avec votre déjeuner ?",
            Some("Courant dans les menus au Québec (synonyme : boisson)."),
        ),
        "guichet" | "guichets" => (
            "nom masculin",
            "Appareil bancaire (guichet automatique) ou comptoir où on reçoit un service.",
            "J'ai besoin de ma carte de débit au guichet automatique.",
            None,
        ),
        "posologie" => (
            "nom féminin",
            "Quantité d'un médicament à prendre et fréquence recommandée par jour.",
            "Lis bien la posologie sur la boîte avant de prendre le sirop.",
            None,
        ),
        "bail" => (
            "nom masculin",
            "Contrat écrit entre un propriétaire et un locataire pour louer un logement.",
            "Au Québec, beaucoup de baux commencent le 1er juillet.",
            None,
        ),
        "locataire" | "locataires" => (
            "nom",
            "Personne qui paie un loyer pour habiter dans un logement qui appartient à quelqu'un d'autre.",
            "Le locataire avise le propriétaire en cas de fuite d'eau.",
            None,
        ),
        "propriétaire" | "proprietaire" => (
            "nom",
            "Personne à qui appartient un immeuble, un logement ou un bien.",
            "Elle téléphone à sa propriétaire pour signaler un problème.",
            None,
        ),
        "pourboire" => (
            "nom masculin",
            "Somme d'argent ajoutée volontairement à la facture pour remercier le service.",
            "Au Québec, on laisse habituellement environ 15 % de pourboire au restaurant.",
            None,
        ),
        "covoiturage" => (
            "nom masculin",
            "Fait de partager une même voiture avec d'autres personnes pour faire un trajet.",
            "Nous faisons du covoiturage pour aller à Québec.",
            None,
        ),
        "peloton" => (
            "nom masculin",
            "Groupe serré de cyclistes qui roulent ensemble durant une course ou une sortie.",
            "Il a attaqué en tête du peloton dans la côte.",
            None,
        ),
        "côte" | "cote" => (
            "nom féminin",
            "Route qui monte (pente ascendante), ou bord de mer selon le contexte.",
            "La montée de Camilien-Houde est une côte connue à Montréal.",
            None,
        ),
        "entraînement" | "entrainement" => (
            "nom masculin",
            "Pratique régulière d'un sport ou d'une compétence pour progresser.",
            "Son entraînement comprend des sorties longues le dimanche.",
            None,
        ),
        "frette" => (
            "adjectif (familier)",
            "Très froid, glacial.",
            "Il fait frette aujourd'hui, mets tes mitaines !",
            Some("Expression familière très typique du Québec."),
        ),
        "mitaine" | "mitaines" => (
            "nom féminin",
            "Gant chaud qui sépare seulement le pouce des quatre autres doigts.",
            "Les mitaines gardent les mains plus au chaud que les gants.",
            Some("Usage courant au Québec (en France : moufles)."),
        ),
        "piasse" | "piastre" | "piastres" => (
            "nom féminin (familier)",
            "Dollar canadien dans la langue parlée au Québec.",
            "Ça coûte cinq piastres au marché.",
            Some("Mot familier québécois pour « dollar »."),
        ),
        "chum" => (
            "nom masculin (familier)",
            "Conjoint (petit ami) ou bon ami selon le contexte.",
            "Je vais au cinéma avec mon chum ce soir.",
            Some("Expression familière très courante au Québec."),
        ),
        "blonde" => (
            "nom féminin (familier)",
            "Conjointe (petite amie) au Québec.",
            "Il part en fin de semaine avec sa blonde.",
            Some("Usage familier très courant au Québec."),
        ),
        "char" => (
            "nom masculin (familier)",
            "Voiture, automobile dans le français parlé du Québec.",
            "J'ai laissé mon char au garage.",
            Some("Usage familier québécois (standard : voiture / auto)."),
        ),
        "achalandé" | "achalande" | "achalandée" => (
            "adjectif",
            "Où il y a beaucoup de monde, de clients ou de circulation.",
            "Le métro est très achalandé à l'heure de pointe.",
            Some("Très courant au Québec pour dire « fréquenté / bondé »."),
        ),
        "inscription" | "inscrire" => (
            "nom / verbe",
            "Action d'enregistrer son nom officiellement pour participer à un cours ou une activité.",
            "La date limite d'inscription est le 2 septembre.",
            None,
        ),
        "règlement" | "règlements" | "reglement" => (
            "nom masculin",
            "Ensemble de règles officielles à respecter dans un lieu ou une organisation.",
            "Il faut respecter les règlements du centre de formation.",
            None,
        ),
        "consigne" | "consignes" => (
            "nom féminin",
            "Instruction claire qui indique ce qu'il faut faire ou ne pas faire.",
            "Lisez bien les consignes avant de commencer l'activité.",
            None,
        ),
        "colis" => (
            "nom masculin",
            "Paquet emballé qu'on envoie ou reçoit par la poste.",
            "Je souhaite envoyer ce colis au bureau de poste.",
            None,
        ),
        "timbre" | "timbres" => (
            "nom masculin",
            "Petite vignette collée sur une enveloppe pour payer l'envoi postal.",
            "Le timbre se colle en haut à droite de l'enveloppe.",
            None,
        ),
        _ => return None,
    };
    Some(entry)
}

#[derive(Deserialize)]
pub(super) struct AiGlossaryJson {
    #[serde(default)]
    pub(super) pos: Option<String>,
    pub(super) definition_fr: String,
    #[serde(default)]
    pub(super) example_fr: Option<String>,
    #[serde(default)]
    pub(super) quebec_note: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct GlossaryResponse {
    pub(super) response: serde_json::Value,
}

impl GlossaryResponse {
    // Workers AI can return the model's JSON already decoded, or as fenced text.
    pub(super) fn parse(self) -> Option<AiGlossaryJson> {
        let parsed: AiGlossaryJson = match self.response {
            serde_json::Value::String(text) => {
                let start = text.find('{')?;
                let end = text.rfind('}')?;
                serde_json::from_str(text.get(start..=end)?).ok()?
            }
            value => serde_json::from_value(value).ok()?,
        };
        (!parsed.definition_fr.trim().is_empty()).then_some(parsed)
    }
}

pub async fn handle_glossary_define(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let body = req.text().await?;
    let payload: GlossaryDefineBody = match serde_json::from_str(&body) {
        Ok(p) => p,
        Err(e) => return Response::error(format!("Invalid glossary payload: {e}"), 400),
    };
    let word_display = payload
        .word
        .trim()
        .trim_matches(|c: char| !c.is_alphanumeric() && c != '\'' && c != '\u{2019}' && c != '-')
        .to_string();
    let lemma_key = normalize_glossary_lemma(&word_display);
    if lemma_key.is_empty() || lemma_key.len() > 64 {
        return Response::error("Mot invalide", 400);
    }

    let db = ctx.env.d1("DB")?;
    let now_iso = Utc::now().to_rfc3339();
    if let Some((pos, def, ex, qc)) = builtin_french_glossary(&lemma_key) {
        let _ = db::upsert_glossary_entry(
            &db,
            &db::GlossaryEntryRow {
                lemma_key: lemma_key.clone(),
                word_display: word_display.clone(),
                pos: Some(pos.to_string()),
                definition_fr: def.to_string(),
                example_fr: Some(ex.to_string()),
                quebec_note: qc.map(str::to_string),
                source: "builtin_qc".to_string(),
                updated_at: now_iso,
            },
        )
        .await;
        return Response::from_json(&json!({
            "available": true,
            "word": word_display,
            "lemma_key": lemma_key,
            "pos": pos,
            "definition_fr": def,
            "example_fr": ex,
            "quebec_note": qc,
            "source": "builtin_qc",
        }));
    }

    let ctx_snippet = payload
        .context
        .as_deref()
        .unwrap_or("")
        .chars()
        .take(220)
        .collect::<String>();
    let sys = "Tu es un dictionnaire de français québécois pour apprenants (A2 à B2). \
               Tu reçois un mot et la phrase où il apparaît. Identifie le sens EXACT du mot dans cette phrase. \
               Attention : un mot capitalisé au milieu d'une phrase peut faire partie d'un nom propre (ex. « Centre Sainte-Marie »). Donne alors le sens du nom commun et précise qu'il s'agit d'un nom propre ou d'un établissement, sans inventer un autre verbe. \
               Vérifie que la classe grammaticale, le genre et l'exemple correspondent bien au contexte. \
               Réponds STRICTEMENT en français (zéro mot anglais). \
               Retourne uniquement un objet JSON valide avec ces clés : \
               {\"pos\":\"nom masculin / nom féminin / nom propre / verbe / adjectif / adverbe / expression\",\"definition_fr\":\"définition simple et exacte en une phrase française\",\"example_fr\":\"un court exemple naturel en français contenant le mot\",\"quebec_note\":null ou \"brève précision en français si c'est un usage québécois\"}.";
    let usr = if ctx_snippet.is_empty() {
        format!("Mot : « {word_display} ». Définis-le en français simple.")
    } else {
        format!(
            "Mot : « {word_display} »\nPhrase (contexte) : « {ctx_snippet} »\nDéfinis le mot tel qu'il est utilisé dans cette phrase."
        )
    };

    // Keep the lemma as the lookup evidence key, but never reuse a different sense.
    let digest = URL_SAFE_NO_PAD.encode(oauth::sha256(format!("{sys}\0{usr}").as_bytes()).await?);
    if let Some(cached) = db::get_glossary_entry(&db, &lemma_key).await? {
        if let Some(model) = cached_model(&cached.source, &digest) {
            let _ = db::touch_glossary_entry(&db, &lemma_key, &now_iso).await;
            return Response::from_json(&json!({
                "available": true,
                "word": word_display,
                "lemma_key": cached.lemma_key,
                "pos": cached.pos,
                "definition_fr": cached.definition_fr,
                "example_fr": cached.example_fr,
                "quebec_note": cached.quebec_note,
                "source": format!("{GLOSSARY_CACHE_PREFIX}{model}"),
                "origin": "ai_generated",
                "model": model,
            }));
        }
    }
    let Some((response, model)) = run_ai_json_with_fallback_model(&ctx, sys, &[], &usr, 180).await
    else {
        // The provider error can contain the entire private request/response.
        worker::console_warn!("Glossary: AI request failed");
        return Response::from_json(&json!({
            "available": false,
            "word": word_display,
            "lemma_key": lemma_key,
            "pos": null,
            "definition_fr": "Définition momentanément indisponible — essaie de comprendre ce mot à partir du contexte.",
            "example_fr": null,
            "quebec_note": null,
            "source": "unavailable",
        }));
    };
    let Some(parsed) = (GlossaryResponse { response }).parse() else {
        worker::console_warn!("Glossary: invalid definition");
        return Response::from_json(&json!({
            "available": false,
            "word": word_display,
            "lemma_key": lemma_key,
            "pos": null,
            "definition_fr": "Définition momentanément indisponible — essaie de comprendre ce mot à partir du contexte.",
            "example_fr": null,
            "quebec_note": null,
            "source": "unavailable",
        }));
    };
    let pos = parsed.pos;
    let def_fr = parsed.definition_fr.trim().to_owned();
    let ex_fr = parsed.example_fr;
    let qc_note = parsed.quebec_note;

    let entry = db::GlossaryEntryRow {
        lemma_key: lemma_key.clone(),
        word_display: word_display.clone(),
        pos: pos.clone(),
        definition_fr: def_fr.clone(),
        example_fr: ex_fr.clone(),
        quebec_note: qc_note.clone(),
        source: format!("{GLOSSARY_CACHE_PREFIX}{model}#{digest}"),
        updated_at: Utc::now().to_rfc3339(),
    };
    let _ = db::upsert_glossary_entry(&db, &entry).await;

    Response::from_json(&json!({
        "available": true,
        "word": word_display,
        "lemma_key": lemma_key,
        "pos": pos,
        "definition_fr": def_fr,
        "example_fr": ex_fr,
        "quebec_note": qc_note,
        "source": format!("{GLOSSARY_CACHE_PREFIX}{model}"),
        "origin": "ai_generated",
        "model": model,
    }))
}
