"""Completeness controls for the local controlled-signer trace reader."""
import unittest
from check_signer_trace import parse

CONFIG='a'*64
VALUE='b'*64
DIGEST='c'*64
VOTE=f'4:0:C:3:{VALUE}'
TEXT=f'Signing 3\nCall {CONFIG} 4 0 -:- {VOTE}\nSigned {VOTE}:{DIGEST}\n'

class TraceReader(unittest.TestCase):
    def test_empty_evidence_is_not_a_pass(self):
        with self.assertRaises(ValueError):parse("Signing 3\n",0)
    def test_complete(self):
        rows=parse(TEXT,1)
        self.assertEqual(rows[0]['vote']['value'],VALUE)
    def test_missing_header(self):
        with self.assertRaises(ValueError):parse(TEXT.split('\n',1)[1],1)
    def test_missing_call(self):
        with self.assertRaises(ValueError):parse('\n'.join(x for x in TEXT.split('\n') if not x.startswith('Call ')),1)
    def test_missing_signed(self):
        with self.assertRaises(ValueError):parse('\n'.join(x for x in TEXT.split('\n') if not x.startswith('Signed ')),1)
    def test_truncated_record(self):
        with self.assertRaises(ValueError):parse(TEXT.rstrip(),1)
    def test_wrong_independent_count(self):
        with self.assertRaises(ValueError):parse(TEXT,2)
    def test_wrong_scope(self):
        with self.assertRaises(ValueError):parse(TEXT.replace(':C:3:',':C:2:'),1)
    def test_call_position_mismatch(self):
        with self.assertRaises(ValueError):parse(TEXT.replace(f'Call {CONFIG} 4 0 ',f'Call {CONFIG} 5 0 '),1)
    def test_malformed_lock(self):
        with self.assertRaises(ValueError):parse(TEXT.replace('-:-','1:'+VALUE),1)
    def test_bad_digest(self):
        with self.assertRaises(ValueError):parse(TEXT.replace(DIGEST,'bad'),1)
    def test_unknown_record(self):
        with self.assertRaises(ValueError):parse(TEXT+'Unknown\n',1)
    def test_dropped_signed_before_publish(self):
        text=TEXT.split('Signed ',1)[0]+f'Publish {VOTE}:{DIGEST}\n'
        with self.assertRaises(ValueError):parse(text,1)

if __name__=='__main__':unittest.main()
