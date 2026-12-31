//! L'interface entière, sans écran : de vrais clics et de vraies touches.

use crate::app::{App, View};
use crate::config::{Store, NONE_DEVICE};
use crate::model::LineState;
use egui::{pos2, Event, Key, Modifiers, PointerButton, Pos2, Rect};

struct Bench {
    ctx: egui::Context,
    app: App,
    time: f64,
    high: f32,
}

impl Bench {
    fn new(name: &str) -> Self {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let store = Store { dir: crate::config::temp_dir(name), trouble: vec![] };
        // Aucune carte son : les essais sont muets.
        let mut c = crate::config::AppConfig::default();
        for d in [&mut c.audio.on_air_out, &mut c.audio.on_air_in, &mut c.audio.off_air_out, &mut c.audio.off_air_in] {
            *d = NONE_DEVICE.into();
        }
        store.save_config(&c).unwrap();
        let app = App::new(&ctx, store);
        let mut b = Self { ctx, app, time: 0.0, high: 860.0 };
        b.frame(vec![]);
        b.frame(vec![]);
        b
    }
    fn frame(&mut self, events: Vec<Event>) {
        self.time += 0.05;
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1380.0, self.high))), time: Some(self.time), events, focused: true, ..Default::default() };
        let app = &mut self.app;
        let _ = self.ctx.run(input, |ctx| {
            app.tick(ctx);
            app.draw(ctx);
        });
    }
    fn click(&mut self, label: &str) {
        self.frame(vec![]);
        let r: Rect = self.ctx.data(|d| d.get_temp(egui::Id::new(("bouton", label.to_string())))).unwrap_or_else(|| panic!("pas de bouton « {label} »"));
        let at = r.center();
        let b = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        self.frame(vec![Event::PointerMoved(at)]);
        self.frame(vec![b(true)]);
        self.frame(vec![b(false)]);
        self.frame(vec![Event::PointerMoved(pos2(2.0, 2.0))]);
    }
    fn key(&mut self, k: Key) {
        let e = |pressed| Event::Key { key: k, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
        self.frame(vec![e(true)]);
        self.frame(vec![e(false)]);
    }
    fn text(&mut self, s: &str) {
        for c in s.chars() {
            self.frame(vec![Event::Text(c.to_string())]);
        }
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.app.store.dir);
    }
}

#[test]
fn clavier_a_l_ecran_et_de_l_ordinateur() {
    let mut b = Bench::new("clavier");
    b.click("Clavier");
    assert!(b.app.view == View::Dial);
    for k in "0612*#".chars() {
        b.click(&k.to_string());
    }
    assert_eq!(b.app.number, "0612*#");
    // Le clavier de l'ordinateur, sans avoir cliqué dans aucun champ.
    b.text("34a5");
    assert_eq!(b.app.number, "0612*#345");
    b.key(Key::Backspace);
    assert_eq!(b.app.number, "0612*#34");
    b.key(Key::Escape);
    assert_eq!(b.app.number, "");
    b.frame(vec![Event::Paste(" 06.12.34 56 78\n".into())]);
    assert_eq!(b.app.number, "0612345678");
    // Sans compte, l'appel est refusé clairement et le numéro reste.
    b.key(Key::Enter);
    assert!(b.app.status_bad && b.app.status.contains("compte") && b.app.number == "0612345678");
    // Appui long sur le zéro : un « + », et pas de zéro en plus.
    b.key(Key::Escape);
    let r: Rect = b.ctx.data(|d| d.get_temp(egui::Id::new(("bouton", "0".to_string())))).unwrap();
    let e = |pressed| Event::PointerButton { pos: r.center(), button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    b.frame(vec![Event::PointerMoved(r.center())]);
    b.frame(vec![e(true)]);
    for _ in 0..20 {
        b.frame(vec![]);
    }
    b.frame(vec![e(false)]);
    b.frame(vec![]);
    assert_eq!(b.app.number, "+");
    b.click("0");
    b.click("0");
    assert_eq!(b.app.number, "+00");
}

#[test]
fn un_appel_de_bout_en_bout() {
    let mut b = Bench::new("appel");
    b.app.test_call();
    b.frame(vec![]);
    assert_eq!(b.app.lines[0].state, LineState::Ringing);
    b.click("Hors antenne");
    assert_eq!(b.app.lines[0].state, LineState::OffAir);
    b.app.test_call();
    b.click("ANTENNE");
    assert_eq!((b.app.lines[0].state, b.app.lines[1].state), (LineState::OffAir, LineState::OnAir));
    b.app.off_air(1);
    b.app.off_air(0);
    assert_eq!(b.app.lines[1].state, LineState::Hold, "le précédent passe en attente");
    // Étiquette et annuaire depuis la fiche.
    b.click("VIP");
    assert_eq!(b.app.lines[0].caller.tag, "VIP");
    b.click("Garder dans l'annuaire");
    assert_eq!(b.app.contacts.entries.len(), 1);
    b.app.hangup(0);
    b.app.hangup(1);
    assert!(!b.app.busy() && b.app.journal.is_empty(), "les essais n'entrent pas dans le journal");
}

#[test]
fn toutes_les_vues_et_la_configuration() {
    let mut b = Bench::new("vues");
    for v in ["Clavier", "Annuaire", "Journal", "Configuration"] {
        b.click(v);
    }
    b.app.stage(&b.ctx.clone(), "standard", 6, None);
    b.frame(vec![]);
    b.click("Configuration");
    for (p, ..) in crate::cfg_view::PAGES {
        b.app.page = p;
        b.frame(vec![]);
        b.frame(vec![]);
        assert!(!b.app.dirty(), "{p:?} : regarder une page ne change rien");
    }
    // Un réglage changé, annulé, puis sauvé.
    b.app.page = crate::cfg_view::CfgPage::Dsp;
    b.click("Anti-retour");
    assert!(b.app.dirty() && b.app.cfg.dsp.echo_on);
    b.click("Annuler");
    assert!(!b.app.dirty());
    b.click("Anti-retour");
    b.click("Sauver");
    assert!(!b.app.dirty() && !b.app.cfg.dsp.echo_on);
    assert!(!b.app.store.load_config().dsp.echo_on);
    // Un compte de plus, puis retiré après confirmation.
    b.app.page = crate::cfg_view::CfgPage::Accounts;
    b.high = 1600.0;
    b.click("Ajouter un compte");
    b.click("Ajouter un compte");
    assert_eq!(b.app.draft.accounts.iter().map(|a| (a.id, a.local_port)).collect::<Vec<_>>(), [(1, 5062), (2, 5072)]);
    b.click("Retirer ce compte");
    b.click("Retirer");
    assert_eq!(b.app.draft.accounts.len(), 1);
    // Moins de lignes que d'appels en cours : aucun n'est coupé.
    b.app.draft.line_count = 2;
    b.click("Sauver");
    assert_eq!(b.app.lines.len(), 6);
    b.app.hangup(5);
    b.frame(vec![]);
    assert_eq!(b.app.lines.len(), 5);
}

/// Un vrai appel entrant, d'un faux opérateur jusqu'au journal.
#[test]
fn compte_appel_journal() {
    use crate::sip_msg::Msg;
    let op = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    op.set_read_timeout(Some(std::time::Duration::from_millis(20))).unwrap();
    let mut b = Bench::new("journal-reel");
    b.app.draft.accounts.push(crate::config::Account { id: 7, name: "Antenne".into(), server: "127.0.0.1".into(), port: op.local_addr().unwrap().port(), username: "0100".into(), local_port: 45_300, rtp_port_start: 45_400, ..Default::default() });
    b.app.save_draft(&b.ctx.clone());
    let wait = |b: &mut Bench, want: &str| {
        let mut buf = [0u8; 8192];
        for _ in 0..300 {
            b.frame(vec![]);
            if let Ok((n, from)) = op.recv_from(&mut buf) {
                if let Some(m) = Msg::parse(&buf[..n]).filter(|m| m.start.contains(want)) {
                    return (m, from);
                }
            }
        }
        panic!("jamais reçu : {want}");
    };
    let (r, from) = wait(&mut b, "REGISTER");
    let mut ok = r.reply(200, "OK", "t", from);
    ok.add("Expires", "300");
    op.send_to(ok.text().as_bytes(), from).unwrap();
    let mut inv = Msg { start: "INVITE sip:0100@x SIP/2.0".into(), ..Default::default() };
    for (n, v) in [("Via", "SIP/2.0/UDP 127.0.0.1;branch=z9hG4bKq"), ("From", "<sip:0612345678@x>;tag=a"), ("To", "<sip:0100@x>"), ("Call-ID", "k"), ("CSeq", "1 INVITE"), ("Contact", "<sip:127.0.0.1>")] {
        inv.add(n, v);
    }
    inv.body = "v=0\r\nc=IN IP4 127.0.0.1\r\nm=audio 45998 RTP/AVP 8\r\n".into();
    op.send_to(inv.text().as_bytes(), from).unwrap();
    wait(&mut b, "180");
    for _ in 0..20 {
        b.frame(vec![]);
    }
    assert!(b.app.lines[0].state == LineState::Ringing && b.app.lines[0].caller.number == "0612345678");
    let mut c = inv.clone();
    c.start = "CANCEL sip:0100@x SIP/2.0".into();
    c.set("CSeq", "1 CANCEL");
    c.body.clear();
    op.send_to(c.text().as_bytes(), from).unwrap();
    wait(&mut b, "487");
    for _ in 0..20 {
        b.frame(vec![]);
    }
    assert!(!b.app.busy() && b.app.missed == 1);
    let j = b.app.store.load_journal();
    assert_eq!((j.len(), j[0].answered, j[0].number.as_str(), j[0].account.as_str()), (1, false, "0612345678", "Antenne"));
}

/// Un appel qui sonne passe directement en attente, depuis le bandeau comme depuis sa case.
#[test]
fn attente_directe() {
    let mut b = Bench::new("attente");
    b.app.test_call();
    b.click("Attente");
    let l = &b.app.lines[0];
    assert!(l.state == LineState::Hold && l.answered.is_some(), "décroché, puis en attente");
    b.click("ANTENNE");
    assert_eq!(b.app.lines[0].state, LineState::OnAir);
}

/// La barre du bas dit la fin de l'appel, au lieu de garder « vous parlez à... ».
#[test]
fn fin_d_appel_annoncee() {
    let mut b = Bench::new("fin-annoncee");
    b.app.test_call();
    b.app.off_air(0);
    assert!(b.app.status.contains("vous parlez"));
    b.app.hangup(0);
    assert!(b.app.status.contains("raccroché par le standard") && !b.app.status_bad, "{}", b.app.status);
    b.app.test_call();
    b.app.hangup(0);
    assert!(b.app.status.contains("refusé"), "{}", b.app.status);
}

/// Un compte qui se ferme ou se rouvre ne prend pas d'ordre : l'appel ne reste pas en « Numérotation » pour toujours.
#[test]
fn appel_pendant_une_reconnexion() {
    let mut b = Bench::new("reconnexion");
    b.app.cfg.accounts.push(crate::config::Account { id: 7, server: "127.0.0.1".into(), username: "0100".into(), ..Default::default() });
    b.app.number = "0612".into();
    b.app.dial("0612");
    assert_eq!(b.app.lines[0].state, LineState::Idle);
    assert!(b.app.status_bad && b.app.status.contains("pas encore connecté") && b.app.number == "0612", "{}", b.app.status);
}

/// Pendant un appel, l'appui long sur le zéro et le « + » n'affichent pas une touche qui ne part pas.
#[test]
fn pas_de_plus_pendant_l_appel() {
    let mut b = Bench::new("plus");
    b.app.test_call();
    b.app.off_air(0);
    b.app.lines[0].call = 5;
    b.app.keys_open = Some(5);
    b.text("+1");
    b.frame(vec![]);
    let at = b.ctx.data(|d| d.get_temp::<Rect>(egui::Id::new(("bouton", "0".to_string())))).unwrap().center();
    let e = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    b.frame(vec![Event::PointerMoved(at)]);
    b.frame(vec![e(true)]);
    (0..20).for_each(|_| b.frame(vec![]));
    b.frame(vec![e(false)]);
    assert_eq!(b.app.lines[0].keys, "10");
}

#[test]
fn station_sans_hors_antenne() {
    let mut b = Bench::new("sans-hors-antenne");
    b.app.test_call();
    b.click("Hors antenne");
    assert_eq!(b.app.lines[0].state, LineState::OffAir);
    b.click("Configuration");
    b.app.page = crate::cfg_view::CfgPage::Audio;
    b.click("Parler aux auditeurs hors antenne");
    b.click("Sauver");
    assert!(!b.app.store.load_config().audio.off_air_enabled);
    assert_eq!(b.app.lines[0].state, LineState::Hold, "la conversation en cours passe en attente");
    // Plus aucun bouton ne mène hors antenne, que l'appel sonne, attende ou soit à l'antenne.
    let gone = |b: &mut Bench| {
        b.ctx.data_mut(|d| d.remove::<Rect>(egui::Id::new(("bouton", "Hors antenne".to_string()))));
        b.frame(vec![]);
        b.ctx.data(|d| d.get_temp::<Rect>(egui::Id::new(("bouton", "Hors antenne".to_string())))).is_none()
    };
    b.click("Standard");
    b.app.test_call();
    b.app.on_air(0);
    assert!(gone(&mut b));
    // Un appel sortant qui décroche attend, faute de standardiste.
    b.app.off_air(1);
    assert_eq!(b.app.lines[1].state, LineState::Hold);
    assert!(gone(&mut b));
}

/// Chaque page dans chaque langue, changée sans relancer ; les fichiers, eux, restent en français.
#[test]
fn toutes_les_langues() {
    let mut b = Bench::new("langues");
    let ctx = b.ctx.clone();
    b.app.stage(&ctx, "standard", 4, None);
    for (code, save, hold, tag) in [("en", "Save", "Hold", "Dedication"), ("es", "Guardar", "Espera", "Dedicatoria"), ("it", "Salva", "Attesa", "Dedica"), ("ja", "保存", "保留", "メッセージ"), ("fr", "Sauver", "Attente", "Dédicace")] {
        b.app.view = View::Config;
        b.app.draft.lang = code.into();
        b.app.preview(&ctx);
        for (p, ..) in crate::cfg_view::PAGES {
            b.app.page = p;
            b.frame(vec![]);
        }
        b.click(save);
        assert_eq!(b.app.store.load_config().lang, code);
        for v in [View::Dial, View::Contacts, View::Journal, View::Standard] {
            b.app.view = v;
            b.frame(vec![]);
        }
        b.app.on_air(0);
        b.click(hold);
        b.app.selected = 0;
        b.app.lines[0].caller.tag.clear();
        b.click(tag);
        assert_eq!(b.app.lines[0].caller.tag, "Dédicace");
        let r = crate::config::Record { at: 1_800_000_000, end: "occupé".into(), tag: "Dédicace".into(), ..Default::default() };
        let c = crate::config::csv(&[r]);
        assert!(c.contains(tag) && (code == "fr") == c.contains("occupé"), "{c}");
    }
    // Un changement de langue abandonné revient à l'ancienne.
    b.app.draft.lang = "en".into();
    b.app.preview(&ctx);
    b.app.cancel_draft(&ctx);
    assert_eq!(crate::i18n::show("occupé"), "occupé");
}

/// La fenêtre d'alerte propose elle aussi l'attente, et n'offre pas le hors antenne à une station qui ne le fait pas.
#[test]
fn alerte_et_attente() {
    let mut b = Bench::new("alerte");
    b.app.cfg.audio.off_air_enabled = false;
    b.app.test_call();
    b.app.test_call();
    let frame = |b: &mut Bench, events: Vec<Event>| {
        b.time += 0.05;
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(860.0, 400.0))), time: Some(b.time), events, ..Default::default() };
        let app = &mut b.app;
        let _ = b.ctx.run(input, |ctx| {
            app.minimized = true;
            app.alert(ctx);
        });
    };
    frame(&mut b, vec![]);
    frame(&mut b, vec![]);
    let find = |b: &Bench, n: &str| b.ctx.data(|d| d.get_temp::<Rect>(egui::Id::new(("bouton", n.to_string()))));
    assert!(find(&b, "Hors antenne").is_none() && find(&b, "Refuser").is_some());
    let at = find(&b, "Attente").unwrap().center();
    for pressed in [true, false] {
        frame(&mut b, vec![Event::PointerMoved(at)]);
        frame(&mut b, vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]);
    }
    assert_eq!(b.app.lines[0].state, LineState::Hold);
    // L'autre sonne toujours, mais l'alerte ne reste pas devant RT Voip.
    assert!(b.app.lines[1].state == LineState::Ringing && b.app.hushed == [b.app.lines[1].call]);
}

/// Une nouvelle version trouvée au lancement s'annonce, mais jamais par-dessus un appel.
#[test]
fn nouvelle_version() {
    let mut b = Bench::new("maj");
    let shown = |b: &mut Bench| {
        b.ctx.data_mut(|d| d.remove::<Rect>(egui::Id::new(("bouton", "Plus tard".to_string()))));
        b.frame(vec![]);
        b.ctx.data(|d| d.get_temp::<Rect>(egui::Id::new(("bouton", "Plus tard".to_string())))).is_some()
    };
    assert!(!shown(&mut b));
    b.app.update_notice = Some(crate::updater::UpdateInfo { version: "1.1".into(), file: "rtvoip_win_1.1.exe".into(), url: String::new(), size: Some(18_536_448), date: None, sha256: None });
    assert!(shown(&mut b));
    b.app.test_call();
    assert!(!shown(&mut b), "l'appel passe avant");
    b.app.hangup(0);
    assert!(shown(&mut b), "elle revient après l'appel");
    b.click("Plus tard");
    assert!(b.app.update_notice.is_none() && !shown(&mut b));
}

/// Une question ouverte bloque tout ce qui est derrière elle.
#[test]
fn question_devant_tout() {
    use crate::app::Confirm;
    let mut b = Bench::new("question");
    b.app.view = View::Dial;
    b.app.number = "0612345678".into();
    b.app.confirm = Some(Confirm::ClearJournal);
    b.key(Key::Enter);
    assert!(!b.app.status_bad, "Entrée n'appelle pas derrière la question");
    b.click("Journal");
    assert!(b.app.view == View::Dial && b.app.confirm.is_some(), "rien ne se clique derrière");
    b.key(Key::Escape);
    assert!(b.app.confirm.is_none() && b.app.number == "0612345678", "Échap ne ferme que la question");
    b.click("Journal");
    assert!(b.app.view == View::Journal);
}

/// Un appel comme un vrai : les essais, eux, n'entrent pas dans le journal.
fn real_call(b: &mut Bench, i: usize, call: u64) {
    b.app.lines[i] = crate::model::PhoneLine { state: LineState::Ringing, incoming: true, call, since: Some(std::time::Instant::now()), state_since: Some(std::time::Instant::now()), ..Default::default() };
}

#[test]
fn notes_et_appels_manques() {
    let mut b = Bench::new("notes");
    // Numéro masqué : l'annuaire ne peut pas garder ses notes, le journal si.
    real_call(&mut b, 0, 1);
    b.app.off_air(0);
    b.app.lines[0].caller.notes = "A gagné le lot\nRappeler".into();
    b.app.hangup(0);
    assert_eq!(b.app.store.load_journal()[0].notes, "A gagné le lot\nRappeler");
    b.app.journal_search = "gagné".into();
    b.click("Journal");
    assert_eq!(b.app.journal_list.1, [0]);
    b.app.journal_search = "rien de tel".into();
    b.frame(vec![]);
    assert!(b.app.journal_list.1.is_empty());
    // Des notes déjà dans l'annuaire ne sont pas recopiées.
    b.app.view = View::Standard;
    real_call(&mut b, 0, 2);
    b.app.off_air(0);
    (b.app.lines[0].caller.number, b.app.lines[0].caller.notes) = ("+33612345678".into(), "fidèle".into());
    b.app.keep_caller(0);
    b.app.hangup(0);
    assert!(b.app.journal[0].notes.is_empty());
    b.app.journal_search = "06 12 34".into();
    b.click("Journal");
    assert_eq!(b.app.journal_list.1, [0], "un numéro reçu avec +33 se trouve en tapant 06");
    // Journal coupé : pas de pastille qui mène à une page vide.
    b.app.view = View::Standard;
    b.app.cfg.log.enabled = false;
    real_call(&mut b, 0, 3);
    b.app.hangup(0);
    assert_eq!((b.app.missed, b.app.journal.len()), (0, 2));
}

#[test]
fn attente_touches_et_fiches() {
    let mut b = Bench::new("attente-fiche");
    real_call(&mut b, 0, 1);
    b.app.off_air(0);
    real_call(&mut b, 1, 2);
    b.app.hold(1);
    assert_eq!(b.app.selected, 1, "la fiche ouverte est celle de l'appel décroché");
    // Le clavier de touches reste à son appel, et un code collé part en entier.
    b.app.selected = 0;
    b.app.keys_open = Some(1);
    b.frame(vec![Event::Paste("1234#".into())]);
    assert_eq!(b.app.lines[0].keys, "1234#");
    b.app.selected = 1;
    b.text("9");
    assert!(b.app.lines[0].keys == "1234#" && b.app.lines[1].keys.is_empty());
    // Une fiche ouverte dans l'annuaire suit ce qui est noté pendant l'appel.
    b.app.lines[0].caller.number = "0612345678".into();
    b.app.keep_caller(0);
    b.app.editing = Some(crate::app::ContactDraft { from: "0612345678".into(), number: "0612345678".into(), c: Default::default() });
    b.app.lines[0].caller.name = "Camille".into();
    b.app.keep_caller(0);
    assert_eq!(b.app.editing.as_ref().unwrap().c.name, "Camille");
    // L'auditeur à l'antenne et celui qui sonne sont affichés ensemble.
    b.app.on_air(0);
    real_call(&mut b, 2, 3);
    b.frame(vec![]);
}

#[test]
fn sauvegarder_dans_le_dossier_affiche() {
    let mut b = Bench::new("dossier");
    let new = b.app.store.dir.join("clé USB");
    let old = new.join("RT Voip 2020-01-01 10h00m00.zip");
    std::fs::create_dir_all(&new).unwrap();
    std::fs::write(&old, "ancienne").unwrap();
    b.app.draft.backup.folder = new.to_string_lossy().into();
    b.app.backup_now();
    for _ in 0..200 {
        b.frame(vec![]);
        if !b.app.backup_busy {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(!b.app.status_bad && b.app.status.contains("clé USB"), "{}", b.app.status);
    assert_eq!(crate::backup::list(&new).len(), 2, "rien n'est effacé dans un dossier pas encore sauvé");
}

/// Cinquante mille appels et deux mille fiches : les pages restent fluides.
#[test]
fn grandes_listes() {
    let mut b = Bench::new("grandes-listes");
    for k in 0..50_000u32 {
        b.app.journal.push(crate::config::Record { at: 1_700_000_000, number: format!("06{k:08}"), name: format!("Auditeur {k}"), incoming: true, ..Default::default() });
        if k < 2_000 {
            b.app.contacts.entries.insert(format!("06{k:08}"), crate::config::Contact { name: format!("Fiche {k}"), ..Default::default() });
        }
    }
    (b.app.journal_rev, b.app.book_rev) = (1, 1);
    (b.app.journal_search, b.app.search) = ("auditeur".into(), "fiche".into());
    for v in [View::Journal, View::Contacts] {
        b.app.view = v;
        b.frame(vec![]);
        let t = std::time::Instant::now();
        (0..20).for_each(|_| b.frame(vec![]));
        let ms = t.elapsed().as_secs_f32() * 50.0;
        println!("{v:?} : {ms:.1} ms par image");
        assert!(ms < 12.0, "{v:?} : {ms:.1} ms");
    }
}
