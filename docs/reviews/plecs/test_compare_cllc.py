import unittest

import numpy as np

from compare_cllc import event_sequence
from event_clusters import compare_clusters
from run_cllc import cli_contact


class CllcEventsTest(unittest.TestCase):
    def test_zero_current_at_contact(self):
        time = np.array([40, 50, 50, 80, 200]) * 1e-9
        vds = np.array([75, 0, 0, 0, 0])
        current = np.array([0, 0, 0, 13, 8])
        self.assertEqual(cli_contact(time, vds, current, 0, 4, 1e-18), time[2])

    def test_zero_current_dropout_breaks_contact(self):
        time = np.array([40, 50, 50, 80, 90, 90, 120, 200]) * 1e-9
        vds = np.array([75, 0, 0, 0, 0, 0, 0, 0])
        current = np.array([0, 0, 2, 13, 0, 0, 10, 8])
        self.assertIsNone(cli_contact(time, vds, current, 0, 7, 1e-18))

    def test_positive_current_on_right_side_marks_contact(self):
        time = np.array([40, 50, 50, 80, 200]) * 1e-9
        vds = np.array([75, 0, 0, 0, 0])
        current = np.array([0, 0, 2, 13, 8])
        self.assertEqual(cli_contact(time, vds, current, 0, 4, 1e-18), time[2])

    def test_cross_family_order_and_simultaneity(self):
        zvs = [{"gate_s": 200e-9, "device": device, "contact_s": 50e-9}
               for device in ("Al", "Bh")]
        flip = {"leftRail": 1, "rightRail": -1, "time_s": 51e-9}
        original = event_sequence({"zvs": zvs, "receiverRailTransitions": [flip]})
        self.assertEqual([len(changes) for _, changes in original], [2, 2])
        self.assertFalse(compare_clusters(original, event_sequence({
            "zvs": zvs, "receiverRailTransitions": [{**flip, "time_s": 49e-9}],
        }))[0])
        self.assertFalse(compare_clusters(original, event_sequence({
            "zvs": [zvs[0], {**zvs[1], "contact_s": 50.5e-9}],
            "receiverRailTransitions": [flip],
        }))[0])
        self.assertEqual(compare_clusters(original, event_sequence({
            "zvs": [zvs[0], {**zvs[1], "contact_s": 50e-9 + 0.005e-12}],
            "receiverRailTransitions": [flip],
        })), (True, 0.))


if __name__ == "__main__":
    unittest.main()
