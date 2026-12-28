import importlib.util,os,subprocess,sys,tempfile,time,threading,statistics
spec=importlib.util.spec_from_file_location('b',os.path.join(sys.argv[2],'bench.py')); b=importlib.util.module_from_spec(spec); spec.loader.exec_module(b)
dm=os.path.abspath(sys.argv[1]); curl=__import__('shutil').which('curl')
def run(size,label):
    b.SIZE=size; b.BODY=os.urandom(size)
    srv=b.ThreadingHTTPServer(('127.0.0.1',0),b.Handler); srv.handle_error=lambda *a:None
    threading.Thread(target=srv.serve_forever,daemon=True).start()
    url=f'http://127.0.0.1:{srv.server_address[1]}/free'
    cases=[('curl',None,{}),('c1 base',1,{}),('c1 buf',1,{'DM_BUF':'1048576'}),('c1 buf nosync',1,{'DM_BUF':'1048576','DM_NOSYNC':'1'}),
           ('c8 base',8,{}),('c8 buf',8,{'DM_BUF':'1048576'}),('c8 nosync',8,{'DM_NOSYNC':'1'}),('c8 buf nosync',8,{'DM_BUF':'1048576','DM_NOSYNC':'1'})]
    times={c[0]:[] for c in cases}
    for _ in range(5):
        for name,c,env in cases:
            with tempfile.TemporaryDirectory() as out:
                cmd=[curl,'-s','-o',os.path.join(out,'f'),url] if c is None else [dm,url,'-d',out,'-n','f','-c',str(c)]
                t=time.perf_counter(); subprocess.run(cmd,check=True,stdout=subprocess.DEVNULL,env={**os.environ,**env}); times[name].append(time.perf_counter()-t)
                assert os.path.getsize(os.path.join(out,'f'))==size
    for n,v in times.items(): print(f'RESULT {label} | {n:14} | {statistics.median(v):.3f} s',flush=True)
    srv.shutdown()
run(1024,'1KiB'); run(64<<20,'64MiB'); run(512<<20,'512MiB')
