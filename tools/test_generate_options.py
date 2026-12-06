"""Contract tests for the offline option generator."""

import copy
import json
from pathlib import Path
import tempfile
import unittest
from unittest import mock

import generate_options as generator


def schema():
    return {
        "scopes": {scope: [] for scope in generator.SCOPES},
        "fields": {receiver: [] for receiver in generator.RECEIVERS},
        "enums": {"Mode": {"ModeOff": "off", "Mode24Hour": "24-hour"}},
    }


def field(method="Count", name="count", kind="int", minimum=-4, maximum=8):
    return {"method": method, "name": name, "type": kind, "min": minimum, "max": maximum}


class GeneratorTests(unittest.TestCase):
    def test_acronym_boundaries_and_digit_leading_choices(self):
        data = schema()
        data["fields"]["ServerOptions"] = [field("HTTPServer2Mode", "http", "Mode", 0, 0)]
        output = generator.render(data)
        self.assertIn("pub fn http_server2_mode(", output)
        self.assertIn("Value24Hour,", output)
        self.assertIn('"24-hour" => Self::Value24Hour', output)

    def test_rejects_method_setter_unsetter_and_constructor_collisions(self):
        for first, second in [("Count", "SetCount"), ("Count", "UnsetCount"), ("Get", "Other"), ("New", "Other")]:
            with self.subTest(first=first, second=second):
                data = schema()
                data["fields"]["ServerOptions"] = [field(first, "first"), field(second, "second")]
                with self.assertRaises(ValueError):
                    generator.render(data)

    def test_duplicate_wire_names_rejected_per_receiver_not_across_receivers(self):
        data = schema()
        data["fields"]["PaneOptions"] = [field()]
        data["fields"]["WindowOptions"] = [field()]
        generator.render(data)
        data["fields"]["PaneOptions"].append(field("Other"))
        with self.assertRaises(ValueError):
            generator.render(data)

    def test_invalid_integer_bounds_and_unknown_type_rejected(self):
        for entry in [field(minimum=9, maximum=8), field(minimum=-(1 << 63) - 1), field(maximum=1 << 63), field(kind="bool"), field(kind="Missing", minimum=0, maximum=0)]:
            with self.subTest(entry=entry):
                data = schema()
                data["fields"]["ServerOptions"] = [entry]
                with self.assertRaises(ValueError):
                    generator.render(data)

    def test_choice_variant_wire_and_type_collisions_rejected(self):
        for enums in [
            {"Mode": {"ModeUnknown": "unknown"}},
            {"Mode": {"ModeOff": "off", "ModeOther": "off"}},
            {"Mode": {"Unrelated": "off"}},
            {"Scope": {"ScopeOff": "off"}},
        ]:
            with self.subTest(enums=enums):
                data = schema()
                data["enums"] = enums
                with self.assertRaises(ValueError):
                    generator.render(data)

    def test_map_order_does_not_change_output(self):
        data = schema()
        data["fields"]["WindowOptions"] = [field("Second", "second"), field("First", "first")]
        data["scopes"]["ScopeWindow"] = ["second", "first"]
        reverse = copy.deepcopy(data)
        reverse["fields"]["WindowOptions"].reverse()
        reverse["scopes"]["ScopeWindow"].reverse()
        reverse["enums"]["Mode"] = dict(reversed(list(reverse["enums"]["Mode"].items())))
        self.assertEqual(generator.render(data), generator.render(reverse))

    def test_check_reports_stale_without_writing(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            schema_path = root / "options.json"
            output = root / "accessors.rs"
            schema_path.write_text(json.dumps(schema()), encoding="utf-8")
            output.write_text("stale", encoding="utf-8")
            with mock.patch.object(generator, "formatted", side_effect=lambda text: text):
                self.assertEqual(generator.generate(schema_path, output, True), 1)
                self.assertEqual(output.read_text(encoding="utf-8"), "stale")
                self.assertEqual(generator.generate(schema_path, output, False), 0)
                before = output.read_bytes()
                self.assertEqual(generator.generate(schema_path, output, True), 0)
                self.assertEqual(output.read_bytes(), before)


if __name__ == "__main__":
    unittest.main()
