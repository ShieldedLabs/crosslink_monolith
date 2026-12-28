"""Bounded transfer-reader controls independent of node execution."""
from copy import deepcopy
import hashlib
import unittest
import native_continuation as reader


class TransferEvidence(unittest.TestCase):
    def setUp(self):
        self.request = next(iter(reader.request_keys(4)))
        self.reply = (66, 12, hashlib.sha256(b'fixture body').hexdigest())
        def event(kind, ordinal, session, key):
            typ, size, digest = key
            return dict(kind=kind, ordinal=ordinal, data=dict(type=typ, bytes=size, digest=digest, session=session))
        self.sender = [event('NativeReceive', 1, 2, self.request), event('NativeOffer', 2, 2, self.reply)]
        self.receiver = [event('NativeOffer', 1, 1, self.request), event('NativeReceive', 2, 1, self.reply)]

    def check(self, sender=None, receiver=None):
        return reader.transfer(self.sender if sender is None else sender,
            self.receiver if receiver is None else receiver, {self.reply: {4}}, (4,))

    def test_paired_transfer_keeps_sessions_process_local(self):
        result = self.check()
        self.assertEqual((result['sender_session'], result['receiver_session']), (2, 1))

    def test_wrong_requested_height(self):
        changed = deepcopy(self.receiver)
        changed[0]['data']['digest'] = next(iter(reader.request_keys(3)))[2]
        with self.assertRaisesRegex(ValueError, 'wrong archive height'):
            self.check(receiver=changed)

    def test_split_local_sessions(self):
        for role in ('sender', 'receiver'):
            changed = deepcopy(getattr(self, role)); changed[1]['data']['session'] = 3
            with self.subTest(role=role), self.assertRaisesRegex(ValueError, 'switched local sessions'):
                self.check(**{role: changed})

    def test_missing_or_reversed_donor_request(self):
        for changed in (self.sender[1:], [dict(self.sender[0], ordinal=3), self.sender[1]]):
            with self.assertRaises(ValueError):
                self.check(sender=changed)

    def test_changed_received_digest(self):
        changed = deepcopy(self.receiver); changed[1]['data']['digest'] = '0'*64
        with self.assertRaisesRegex(ValueError, 'wrong received phase range'):
            self.check(receiver=changed)

    def test_status_fingerprints_bind_chain_length(self):
        self.assertEqual(reader.status_key(4),
                         (64, 9, hashlib.sha256(bytes.fromhex('400400000000000000')).hexdigest()))
        self.assertNotEqual(reader.status_key(4), reader.status_key(5))


class StoredEvidence(unittest.TestCase):
    def setUp(self):
        self.decisions = [dict(tfc=str(i)*64, snapshot=str(i+5)*64) for i in range(5)]
        self.events = [dict(kind='Decided', fields=[source, str(h), self.decisions[h]['tfc'],
                       self.decisions[h]['snapshot']]) for source, h in
                       [('Stored', h) for h in range(4)]+[('Fetched', 4)]]

    def test_legitimate_stored_prefix_is_separate_from_fetched4(self):
        rows = reader.decision_admissions(self.events, self.decisions, 'receiver1')
        self.assertEqual([r['fields'][:2] for r in rows], [['Fetched', '4']])

    def test_missing_or_misleading_stored_callback(self):
        for fault in ('missing', 'identity', 'import'):
            changed = deepcopy(self.events)
            if fault == 'missing':
                del changed[2]
            elif fault == 'identity':
                changed[2]['fields'][2] = 'bad'
            else:
                changed[2]['fields'][0] = 'Import'
            with self.subTest(fault=fault), self.assertRaises(ValueError):
                reader.decision_admissions(changed, self.decisions, 'receiver1')

    def test_stored4_cannot_replace_new_fetched_admission(self):
        changed = deepcopy(self.events); changed[-1]['fields'][0] = 'Stored'
        with self.assertRaises(ValueError):
            reader.decision_admissions(changed, self.decisions, 'receiver1')
        final = deepcopy(self.events)
        final[-1]['fields'][0] = 'Stored'
        self.assertEqual(reader.decision_admissions(final, self.decisions, 'receiver2'), [])


if __name__ == '__main__':
    unittest.main()
