import ctypes as c, glob
m = c.CDLL('libmpv.so.2'); m.mpv_create.restype = c.c_void_p; m.mpv_wait_event.restype = c.c_void_p
class E(c.Structure): _fields_ = [('id', c.c_int), ('error', c.c_int), ('user', c.c_uint64), ('data', c.POINTER(c.c_int))]
bad = 0
for f in sorted(glob.glob('/tmp/try/s.*')):
    h = c.c_void_p(m.mpv_create())
    for k, v in (('ao', 'null'), ('vid', 'no'), ('load-scripts', 'no')): m.mpv_set_option_string(h, k.encode(), v.encode())
    assert m.mpv_initialize(h) == 0
    m.mpv_command_string(h, b'loadfile ' + f.encode())
    while True:
        e = c.cast(c.c_void_p(m.mpv_wait_event(h, c.c_double(20))), c.POINTER(E)).contents
        if e.id in (0, 7): break
    good = e.id == 7 and e.data[0] == 0; bad += not good
    print(f, 'plays to its end' if good else f'FAILS {e.id} {e.data[0] if e.id else ""} {e.data[1] if e.id else ""}', flush=True)
raise SystemExit(bad)
