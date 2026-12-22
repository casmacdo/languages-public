#!/usr/bin/env python3
"""Unit tests for the unified content registry and its anti-poisoning gates."""

from __future__ import annotations

import csv
import hashlib
import sqlite3
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import content_registry as cr


class ContentRegistryTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        self.inbox = self.root / "inbox"
        self.db_path = self.root / "registry.sqlite3"
        self.conn = cr.connect_db(self.db_path)

    def tearDown(self) -> None:
        self.conn.close()
        self.tmp.cleanup()

    def _make_batch(self, name: str, toml_text: str, files: dict[str, bytes], inv_rows: list[dict]) -> Path:
        bdir = self.inbox / name
        (bdir / "files").mkdir(parents=True, exist_ok=True)
        (bdir / "batch.toml").write_text(toml_text, encoding="utf-8")
        for rel, data in files.items():
            p = bdir / rel
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_bytes(data)
        if inv_rows:
            cols = list(inv_rows[0].keys())
            with (bdir / "inventory.csv").open("w", encoding="utf-8", newline="") as f:
                w = csv.DictWriter(f, fieldnames=cols)
                w.writeheader()
                w.writerows(inv_rows)
        return bdir

    def test_refuses_batch_missing_provenance(self) -> None:
        bdir = self.inbox / "bad-batch"
        bdir.mkdir(parents=True)
        with self.assertRaises(ValueError):
            cr.register_batch(self.conn, bdir)
        (bdir / "batch.toml").write_text('collected_at = "2026-12-21"\n', encoding="utf-8")
        with self.assertRaises(ValueError):
            cr.register_batch(self.conn, bdir)

    def test_quarantines_executables_and_sha_mismatch(self) -> None:
        good = b"Bonjour le Quebec"
        good_sha = hashlib.sha256(good).hexdigest()
        bdir = self._make_batch(
            "2026-12-21-test",
            'publisher = "MIFI"\ncollected_at = "2026-12-21"\nrights = "private_use"\n',
            {
                "files/good.txt": good,
                "files/tampered.txt": b"altered bytes",
                "files/N1_N2_CO.exe": b"MZ...",
            },
            [
                {"file": "files/good.txt", "sha256": good_sha, "title": "Good", "level": "Niveau 3"},
                {"file": "files/tampered.txt", "sha256": good_sha, "title": "Tampered", "level": "Niveau 3"},
                {"file": "files/N1_N2_CO.exe", "sha256": "", "title": "Exe", "level": "Niveau 1"},
            ],
        )
        stats = cr.register_batch(self.conn, bdir)
        self.assertEqual(stats["registered"], 1)
        self.assertEqual(stats["quarantined"], 2)
        reasons = {r["reason"] for r in self.conn.execute("SELECT reason FROM quarantine_log")}
        self.assertEqual(reasons, {"sha256_mismatch", "blocked_executable:.exe"})
        self.assertTrue(cr.run_integrity_checks(self.conn)["ok"])

    def test_level_precedence_conflicts_and_frequency_cannot_gate(self) -> None:
        # Insert frequency claim (can_gate=0) -> never resolves a level
        self.conn.execute(
            """INSERT INTO level_claims
               (subject_type, subject_id, evidence_source, scale, label_verbatim, normalized_qc, can_gate)
               VALUES ('source_file', '10', 'flelex_frequency', 'CEFR', 'C2', 'qc11', 0)"""
        )
        self.assertIsNone(cr.resolve_best_qc_level(self.conn, "source_file", "10"))

        # Add publisher_course_section -> resolves to qc3
        self.conn.execute(
            """INSERT INTO level_claims
               (subject_type, subject_id, evidence_source, scale, label_verbatim, normalized_qc, can_gate)
               VALUES ('source_file', '10', 'publisher_course_section', 'publisher', 'Niveau 3', 'qc3', 1)"""
        )
        self.assertEqual(cr.resolve_best_qc_level(self.conn, "source_file", "10"), "qc3")

        # Conflicting publisher title -> blocks resolution (returns None)
        self.conn.execute(
            """INSERT INTO level_claims
               (subject_type, subject_id, evidence_source, scale, label_verbatim, normalized_qc, can_gate)
               VALUES ('source_file', '10', 'publisher_title', 'publisher', 'Niveau 8', 'qc8', 1)"""
        )
        self.assertIsNone(cr.resolve_best_qc_level(self.conn, "source_file", "10"))

    def test_strict_eligible_view_blocks_ai_holdout_and_unkeyed_questions(self) -> None:
        blob = "a" * 64
        ts = cr.now_iso()
        self.conn.execute(
            """INSERT INTO batches VALUES
               ('b1','x','MIFI','API','2024','https://x','2026-12-21','c','1','u','pub','private_use','',
                '','MIFI','publisher','mifi','practice','',?)""",
            (ts,),
        )
        self.conn.execute("INSERT INTO source_blobs VALUES (?,10,'text/plain','p',?)", (blob, ts))
        run_id = self.conn.execute(
            "INSERT INTO extraction_runs(adapter,adapter_version,batch_id,tool_versions_json,started_at) VALUES ('t','1','b1','{}',?)",
            (ts,),
        ).lastrowid

        def add_item(iid: str, kind: str, origin: str, validity: str, role: str = "practice") -> str:
            ver = hashlib.sha256(iid.encode()).hexdigest()
            self.conn.execute(
                """INSERT INTO content_items VALUES
                   (?,?, 'b1', NULL, ?, ?, ?, 'CO', 'qc3', '{}', '', 'Q', '', '[]', '', ?, 'netquiz_js', ?, ?, ?)""",
                (iid, ver, blob, run_id, kind, origin, validity, role, ts),
            )
            return ver

        v_ok = add_item("ok_q", "multiple_choice", "publisher_original", "key_matched")
        self.conn.execute(
            "INSERT INTO answer_keys VALUES (NULL, ?, ?, 0, 'Oui', 'oui', 'publisher_embedded_key', 'loc', ?, '')",
            ("ok_q", v_ok, blob),
        )
        add_item("unkeyed_q", "multiple_choice", "publisher_original", "key_matched")  # no answer_keys row!
        v_ai = add_item("ai_q", "multiple_choice", "ai_draft", "key_matched")
        self.conn.execute(
            "INSERT INTO answer_keys VALUES (NULL, ?, ?, 0, 'Oui', 'oui', 'publisher_embedded_key', 'loc', ?, '')",
            ("ai_q", v_ai, blob),
        )
        v_hold = add_item("delf_q", "multiple_choice", "publisher_original", "key_matched", role="holdout")
        self.conn.execute(
            "INSERT INTO answer_keys VALUES (NULL, ?, ?, 0, 'Oui', 'oui', 'publisher_embedded_key', 'loc', ?, '')",
            ("delf_q", v_hold, blob),
        )
        add_item("ok_tr", "transcript", "publisher_original", "source_matched")

        eligible = {r["item_id"] for r in self.conn.execute("SELECT item_id FROM strict_eligible_items")}
        self.assertEqual(eligible, {"ok_q", "ok_tr"})

    def test_copy_check_normalization_preserves_accents_and_splits_ligatures(self) -> None:
        self.assertEqual(cr.normalize_for_copy_check("a\ufb01n  de\u00a0lire"), "afin de lire")
        self.assertNotEqual(cr.normalize_for_copy_check("été"), cr.normalize_for_copy_check("ete"))
        # Real pdftotext bug caught on N3_CO_Int-09: stripped hyphen must FAIL strict check
        self.assertFalse(cr.pages_match_strict("Estce vrai ?", "Est- ce vrai ?"))
        # Pure PDF stream header/footer reordering with identical tokens passes
        self.assertTrue(cr.pages_match_strict("HEADER\nBonjour Québec.", "Bonjour Québec.\nHEADER"))

    def test_ccdmd_netquiz_extraction(self) -> None:
        sample_js = (
            "gNQ4.quizTitle = 'Test Québec';\n"
            "page = gNQ4.newPage();\n"
            "page.title = '<b>Verbes - Niveau 3</b>';\n"
            "page.initQuestionMultipleChoices(1);\n"
            "page.statement = 'Choisissez la bonne forme.';\n"
            "page.consigne = 'Cliquez.';\n"
            "page.question.addChoice('Je prends le bus.', 0, 'Bravo!', true);\n"
            "page.question.addChoice('Je prend le bus.', 0, 'Non.', false);\n"
        ).encode("latin-1")
        sha = hashlib.sha256(sample_js).hexdigest()
        bdir = self._make_batch(
            "2026-12-21-ccdmd-piqure-du-francais",
            'publisher = "CCDMD"\ncollected_at = "2026-12-21"\nrights = "private_use"\n',
            {"files/ex_1_main.js": sample_js},
            [{"file": "files/ex_1_main.js", "sha256": sha, "title": "Test Québec"}],
        )
        cr.register_batch(self.conn, bdir)
        written, queued = cr.extract_ccdmd_netquiz(self.conn, self.inbox, bdir.name)
        self.assertEqual((written, queued), (1, 0))
        row = self.conn.execute("SELECT * FROM strict_eligible_items").fetchone()
        self.assertEqual(row["resolved_qc_level"], "qc3")
        self.assertEqual(row["validity"], "key_matched")
        keys = [r["accepted_text"] for r in self.conn.execute("SELECT accepted_text FROM answer_keys")]
        self.assertEqual(keys, ["Je prends le bus."])

    def test_pos_disambiguation_fixes_homographs(self) -> None:
        cands = [("porte", "porte", "noun", "{}"), ("porter", "porter", "verb", "{}")]
        self.assertEqual(cr.choose_pos_candidate(cands, "la")[2], "noun")
        self.assertEqual(cr.choose_pos_candidate(cands, "il")[2], "verb")

    def test_ccdmd_marqueurs_and_strict_release_excludes_holdout(self) -> None:
        html_doc = (
            "<html><body><article><header><h1>Repérez les marqueurs.</h1></header>"
            "<div id='contenu'><span class='ajouterErreur'>Je reste </span>"
            "<button type='button' id='mot001'>parce que</button>"
            "<span class='ajouterErreur'> il pleut.</span></div></article></body></html>"
        ).encode()
        sha = hashlib.sha256(html_doc).hexdigest()
        bdir = self._make_batch(
            "2026-12-21-ccdmd-marqueurs-de-relation",
            'publisher = "CCDMD"\ncollected_at = "2026-12-21"\nrights = "private_use"\n',
            {"files/marqueurs_001.html": html_doc},
            [{"file": "files/marqueurs_001.html", "sha256": sha, "title": "Marqueurs 1"}],
        )
        cr.register_batch(self.conn, bdir)
        written, queued = cr.extract_ccdmd_marqueurs(self.conn, self.inbox, bdir.name)
        self.assertEqual((written, queued), (1, 0))
        rel = cr.export_strict_release(self.conn, self.root / "releases")
        self.assertEqual(rel["card_count"], 1)
        self.assertEqual(rel["holdout_count"], 0)
        self.assertEqual(len(rel["release_id"]), 64)

    def test_database_immutability_triggers_block_update_and_delete(self) -> None:
        html_doc = (
            b"<html><body><article><div id='contenu'>Je reste "
            b"<button type='button' id='mot001'>parce que</button> il pleut.</div></article></body></html>"
        )
        sha = hashlib.sha256(html_doc).hexdigest()
        bdir = self._make_batch(
            "2026-12-21-ccdmd-marqueurs-de-relation",
            'publisher = "CCDMD"\ncollected_at = "2026-12-21"\nrights = "private_use"\n',
            {"files/marqueurs_001.html": html_doc},
            [{"file": "files/marqueurs_001.html", "sha256": sha, "title": "Marqueurs 1"}],
        )
        cr.register_batch(self.conn, bdir)
        cr.extract_ccdmd_marqueurs(self.conn, self.inbox, bdir.name)
        with self.assertRaises(sqlite3.IntegrityError):
            self.conn.execute("UPDATE content_items SET prompt_fr = 'tampered'")
        with self.assertRaises(sqlite3.IntegrityError):
            self.conn.execute("DELETE FROM content_items")
        with self.assertRaises(sqlite3.IntegrityError):
            self.conn.execute("UPDATE answer_keys SET accepted_text = 'tampered'")
        with self.assertRaises(sqlite3.IntegrityError):
            self.conn.execute("DELETE FROM answer_keys")
        self.assertTrue(cr.run_integrity_checks(self.conn)["ok"])

    def test_francolab_docx_bold_answer_and_dotted_leader_copy_check(self) -> None:
        self.assertTrue(cr.pages_match_strict("Chapitre 1 ..... 4", "Chapitre 1 . . . . 4"))
        self.assertTrue(cr.is_open_ended_teacher_note("(Réponses personnelles)"))
        self.assertTrue(cr.is_open_ended_teacher_note("au choix (fictifs ou non)"))
        self.assertFalse(cr.is_open_ended_teacher_note("chez le dentiste"))
        xml_body = (
            b'<?xml version="1.0" encoding="UTF-8"?>'
            b'<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>'
            b'<w:p><w:r><w:t>Parfois, je joue dans un </w:t></w:r>'
            b'<w:r><w:rPr><w:b/></w:rPr><w:t>tournoi</w:t></w:r>'
            b'<w:r><w:t> pendant la fin de semaine.</w:t></w:r></w:p>'
            b'<w:p><w:r><w:t>Quel rapport vois-tu avec ton milieu de travail ? </w:t></w:r>'
            b'<w:r><w:rPr><w:b/></w:rPr><w:t>(R\xc3\xa9ponses personnelles)</w:t></w:r></w:p>'
            b'</w:body></w:document>'
        )
        bdir = self.inbox / "2026-12-21-francolab-tv5"
        (bdir / "files").mkdir(parents=True, exist_ok=True)
        docx_path = bdir / "files/fiche-enseignant-demo.docx"
        with zipfile.ZipFile(docx_path, "w") as zf:
            zf.writestr("word/document.xml", xml_body)
        sha = hashlib.sha256(docx_path.read_bytes()).hexdigest()
        (bdir / "batch.toml").write_text('publisher = "TV5"\ncollected_at = "2026-12-21"\n', encoding="utf-8")
        with (bdir / "inventory.csv").open("w", encoding="utf-8", newline="") as f:
            w = csv.DictWriter(f, fieldnames=["file", "sha256", "title"])
            w.writeheader()
            w.writerow({"file": "files/fiche-enseignant-demo.docx", "sha256": sha, "title": "Demo"})
        cr.register_batch(self.conn, bdir)
        written, _ = cr.extract_francolab_docx_qa(self.conn, self.inbox, bdir.name)
        self.assertEqual(written, 1)
        row = self.conn.execute("SELECT prompt_fr, validity FROM strict_eligible_items").fetchone()
        self.assertEqual(row["validity"], "key_matched")
        self.assertIn("___", row["prompt_fr"])
        ans = self.conn.execute("SELECT accepted_text FROM answer_keys").fetchone()[0]
        self.assertEqual(ans, "tournoi")

    def test_ccdmd_jeu_json_supports_dual_valid_pronunciations_and_audio_link(self) -> None:
        import json as _json
        payload = _json.dumps({
            "version_app": "1.016",
            "modules": [{
                "nom": "a",
                "questions": [
                    {
                        "id": "mod_a_2",
                        "son": "mot2",
                        "phrase": "Son <span>agenda</span> ne se vide jamais.",
                        "choix1": "a-JIN-da",
                        "choix2": "a-GEN-da",
                        "remarque": "Les deux prononciations sont admises.",
                        "reponse": "12",
                    }
                ],
            }],
        }).encode("utf-8")
        mp3_1 = b"ID3dummy1"
        mp3_2 = b"ID3dummy2"
        bdir = self._make_batch(
            "2026-12-21-ccdmd-prononciation",
            'publisher = "CCDMD"\ncollected_at = "2026-12-21"\nrights = "private_use"\n',
            {
                "files/prononciation_data.json": payload,
                "files/audio/mot2_1.mp3": mp3_1,
                "files/audio/mot2_2.mp3": mp3_2,
            },
            [
                {"file": "files/prononciation_data.json", "sha256": hashlib.sha256(payload).hexdigest(), "title": "Pron"},
                {"file": "files/audio/mot2_1.mp3", "sha256": hashlib.sha256(mp3_1).hexdigest(), "title": "mot2_1"},
                {"file": "files/audio/mot2_2.mp3", "sha256": hashlib.sha256(mp3_2).hexdigest(), "title": "mot2_2"},
            ],
        )
        cr.register_batch(self.conn, bdir)
        written, queued = cr.extract_ccdmd_jeu_json(self.conn, self.inbox, bdir.name)
        self.assertEqual((written, queued), (3, 0))
        keys = sorted(r[0] for r in self.conn.execute("SELECT accepted_text FROM answer_keys"))
        self.assertEqual(keys, ["a-GEN-da", "a-JIN-da"])
        links = self.conn.execute("SELECT count(*) FROM item_links WHERE relation='has_audio'").fetchone()[0]
        self.assertEqual(links, 2)

    def test_deterministic_verb_cloze_skips_homographs_and_links_parent(self) -> None:
        lex_path = self.root / "lex.sqlite3"
        lex = sqlite3.connect(lex_path)
        lex.executescript("""
            CREATE TABLE entries(id INTEGER PRIMARY KEY, lemma TEXT, pos TEXT);
            CREATE TABLE forms(entry_id INTEGER, surface TEXT, surface_key TEXT, features TEXT);
            INSERT INTO entries VALUES (1, 'vouloir', 'verb'), (2, 'être', 'verb'), (3, 'suivre', 'verb');
            INSERT INTO forms VALUES
                (1, 'voulons', 'voulons', '{"grammaticalMood":["indicative"],"grammaticalTense":["present"],"grammaticalPerson":["firstPerson"],"grammaticalNumber":["plural"]}'),
                (2, 'suis', 'suis', '{"grammaticalMood":["indicative"],"grammaticalTense":["present"],"grammaticalPerson":["firstPerson"],"grammaticalNumber":["singular"]}'),
                (3, 'suis', 'suis', '{"grammaticalMood":["indicative"],"grammaticalTense":["present"],"grammaticalPerson":["firstPerson"],"grammaticalNumber":["singular"]}');
        """)
        lex.commit()
        lex.close()

        blob = "b" * 64
        ts = cr.now_iso()
        self.conn.execute(
            """INSERT INTO batches VALUES
               ('b1','x','MIFI','API','2024','https://x','2026-12-21','c','1','u','pub','private_use','',
                '','MIFI','publisher','mifi','practice','',?)""",
            (ts,),
        )
        self.conn.execute("INSERT INTO source_blobs VALUES (?,10,'text/plain','p',?)", (blob, ts))
        run_id = self.conn.execute(
            "INSERT INTO extraction_runs(adapter,adapter_version,batch_id,tool_versions_json,started_at) VALUES ('t','1','b1','{}',?)",
            (ts,),
        ).lastrowid
        ver = hashlib.sha256(b"parent_tr").hexdigest()
        self.conn.execute(
            """INSERT INTO content_items VALUES
               ('mifi:tr:1', ?, 'b1', NULL, ?, ?, 'transcript', 'CO', 'qc3', '{}', '', 'T',
                'Je suis content de venir ici aujourd’hui. fragment minuscule où nous voulons tester le rejet. Nous voulons prendre un rendez-vous demain matin.',
                '[]', '', 'publisher_original', 'dual_pdf_text', 'source_matched', 'practice', ?)""",
            (ver, blob, run_id, ts),
        )
        res = cr.generate_deterministic_derivatives(self.conn, lex_path)
        self.assertEqual(res["written"], 1)
        self.assertGreaterEqual(res["skipped_ambiguous"], 1)
        row = self.conn.execute(
            "SELECT origin, prompt_fr, validity FROM strict_eligible_items WHERE kind='cloze'"
        ).fetchone()
        self.assertEqual(row["origin"], "deterministic_derivative")
        self.assertEqual(row["validity"], "key_matched")
        self.assertIn("_____ (vouloir, présent de l’indicatif)", row["prompt_fr"])
        ans = self.conn.execute("SELECT accepted_text, evidence_kind FROM answer_keys").fetchone()
        self.assertEqual((ans[0], ans[1]), ("voulons", "deterministic_rule"))
        link = self.conn.execute("SELECT relation, to_item_id FROM item_links").fetchone()
        self.assertEqual((link[0], link[1]), ("derived_from", "mifi:tr:1"))


if __name__ == "__main__":
    unittest.main()
