"""Check transport of exceptions without transferring a live camera or receipt."""

import copy
import pickle
from concurrent.futures import ProcessPoolExecutor
from multiprocessing import get_context

from peer import G2, Peer

from grafton_visca import Camera, ErrorKind, ViscaError


def assert_round_trips(test, error):
    def compare(original, restored):
        test.assertIs(type(restored), type(original))
        test.assertEqual(str(restored), str(original))
        test.assertEqual(vars(restored), vars(original))
        if isinstance(original, BaseExceptionGroup):
            for before, after in zip(
                original.exceptions, restored.exceptions, strict=True
            ):
                compare(before, after)
        else:
            test.assertEqual(restored.args, original.args)

    error.add_note("Retain this evidence for the operator")
    for clone in (copy.copy, copy.deepcopy):
        with test.subTest(copy=clone.__name__):
            compare(error, clone(error))
    for protocol in range(pickle.HIGHEST_PROTOCOL + 1):
        with test.subTest(protocol=protocol):
            compare(error, pickle.loads(pickle.dumps(error, protocol)))


def _reject_motion():
    with Peer() as peer:
        try:
            with Camera.tcp(peer.address, profile=G2) as camera:
                camera.zoom.set_position(G2.zoom.optical_codes.max + 1)
        except ViscaError as error:
            assert not peer.writes
            error.add_note("worker validation")
            raise


def check_worker():
    with ProcessPoolExecutor(max_workers=1, mp_context=get_context("spawn")) as pool:
        try:
            pool.submit(_reject_motion).result(timeout=5)
        except ViscaError as error:
            assert error.kind is ErrorKind.INVALID_PARAMETER
            assert error.__notes__ == ["worker validation"]
        else:
            raise AssertionError("worker accepted an out-of-range zoom")
        assert pool.submit(abs, -1).result(timeout=5) == 1
