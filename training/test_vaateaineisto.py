import hashlib
import tempfile
import unittest
from pathlib import Path

from vaateaineisto import lue_hyvaksytyt, tarkista_rivi


class VaateaineistoTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.images = self.root / "images"
        self.images.mkdir()
        self.image = self.images / "sample.jpg"
        self.image.write_bytes(b"not an image; validator checks provenance hash")
        self.row = {
            "id": "File:sample.jpg",
            "sivu": "https://commons.wikimedia.org/wiki/File:sample.jpg",
            "tekija": "Unknown author",
            "lisenssi": "Public domain",
            "lisenssi_url": "",
            "tiedosto": "sample.jpg",
            "sha256": hashlib.sha256(self.image.read_bytes()).hexdigest(),
            "tila": "hyvaksytty",
            "kuvaluokka": "valokuva_ihmisista_vaatteissa",
            "koulutuskaytto": True,
            "mallijulkaisu_sallittu": True,
            "oikeudet_tarkistettu": True,
            "oikeusperuste": "Commons-tiedostosivulta varmistettu US federal work -PD-merkintä.",
            "oikeustarkastaja": "reviewer",
            "oikeustarkistettu_pvm": "2026-11-28",
            "sisalto_tarkistettu": True,
            "sisallontarkastaja": "reviewer",
            "sisalto_tarkistettu_pvm": "2026-11-28",
        }

    def test_explicitly_approved_public_domain_photo_passes(self):
        self.assertEqual(tarkista_rivi(self.row, self.images), [])

    def test_pending_candidate_is_not_accepted(self):
        row = dict(self.row, tila="odottaa_kasitarkistusta")
        self.assertIn("tila ei ole hyvaksytty", tarkista_rivi(row, self.images))

    def test_non_photo_reference_is_not_training_data(self):
        row = dict(self.row, kuvaluokka="museoesine")
        self.assertIn("kuvaluokkaa ei ole manuaalisesti hyväksytty vaatetusvalokuvaksi",
                      tarkista_rivi(row, self.images))

    def test_no_known_restrictions_is_not_an_allowed_license(self):
        row = dict(self.row, lisenssi="No known copyright restrictions")
        self.assertIn("lisenssi ei ole hyväksytyllä CC0/PD/CC BY -listalla",
                      tarkista_rivi(row, self.images))

    def test_cc_by_requires_attribution_identity(self):
        row = dict(self.row, lisenssi="CC BY 4.0", lisenssi_url="https://creativecommons.org/licenses/by/4.0",
                   tekija="Unknown author")
        self.assertTrue(any("tekijä puuttuu" in reason for reason in tarkista_rivi(row, self.images)))

    def test_changed_image_is_not_accepted(self):
        self.image.write_bytes(b"changed")
        self.assertIn("kuvatiedoston SHA-256 ei vastaa manifestia", tarkista_rivi(self.row, self.images))

    def test_path_escape_is_rejected(self):
        row = dict(self.row, tiedosto="..\\outside.jpg")
        self.assertIn("tiedosto-polun on oltava kuvat-kansion sisäinen suhteellinen polku",
                      tarkista_rivi(row, self.images))

    def test_manifest_reader_fails_closed(self):
        manifest = self.root / "approved.jsonl"
        manifest.write_text('{"tila":"odottaa"}\n', encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "ei kelpaa"):
            lue_hyvaksytyt(manifest, self.images)


if __name__ == "__main__":
    unittest.main()