import unittest
from pathlib import Path
from unittest.mock import patch

import inventory_extension


ROOT = Path(__file__).resolve().parent.parent
PANEL_UI = inventory_extension.PANEL_UI
FRAMEWORK_NEW_AGENT = "extension/vscode-framework/command/facade.newAgent"
NEW_AGENT_REGISTRATION = "vscode.commands.registerCommand(COMMANDS.newAgent, () => launch.newAgent())"


class ExtensionCommandInventoryTests(unittest.TestCase):
    def mutate_registration(self, replacement):
        read = inventory_extension._read

        def changed(root, path):
            source = read(root, path)
            if path == PANEL_UI:
                self.assertEqual(source.count(NEW_AGENT_REGISTRATION), 1)
                return source.replace(NEW_AGENT_REGISTRATION, replacement)
            return source

        return patch.object(inventory_extension, "_read", side_effect=changed)

    def test_whitespace_preserves_framework_registration_of_shared_command(self):
        expected = inventory_extension.discover(ROOT)
        with self.mutate_registration(NEW_AGENT_REGISTRATION.replace("(", "( ", 1)):
            actual = inventory_extension.discover(ROOT)
        self.assertEqual(actual[FRAMEWORK_NEW_AGENT], PANEL_UI)
        self.assertEqual(actual, expected)

    def test_literal_bracket_member_preserves_framework_registration(self):
        expected = inventory_extension.discover(ROOT)
        for member in ("['registerCommand']", '[ "registerCommand" ]'):
            with self.subTest(member=member), self.mutate_registration(
                NEW_AGENT_REGISTRATION.replace(".registerCommand", member)
            ):
                actual = inventory_extension.discover(ROOT)
                self.assertEqual(actual[FRAMEWORK_NEW_AGENT], PANEL_UI)
                self.assertEqual(actual, expected)

    def test_unfamiliar_serving_registration_is_rejected(self):
        changed = NEW_AGENT_REGISTRATION.replace("COMMANDS.newAgent", "commandForNewAgent()")
        with self.mutate_registration(changed):
            with self.assertRaisesRegex(
                ValueError, r"ui/commands/panel\.ts: unrecognized framework serving command registration .*commandForNewAgent"
            ):
                inventory_extension.discover(ROOT)


if __name__ == "__main__":
    unittest.main()
