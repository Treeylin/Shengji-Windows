"""MCP contract parity. Only use a local QA executable with --test-library."""
import json, subprocess, sys, os, argparse, tempfile, shutil, pathlib
from pathlib import Path
P=Path(__file__).resolve().parents[1]
def must(x,msg):
    if not x:raise ValueError(msg)
def invoke(exe,root,mode,calls):
    req=[dict(id=1,method='initialize',params={'protocolVersion':'2025-11-25','capabilities':{},'clientInfo':{'name':'Parity','version':'1'}}),dict(method='notifications/initialized'),dict(id=2,method='tools/list')]
    for k,(name,args) in enumerate(calls,3):
        req.append(dict(id=k,method='tools/call',params=dict(name=name,arguments=args)))
    raw=''.join(json.dumps(dict(x,jsonrpc='2.0'))+'\n' for x in req).encode()
    cmd=[str(exe)]+mode+['--test-library',str(root)]
    r=subprocess.run(cmd,input=raw,capture_output=True,timeout=35,check=True)
    records=[json.loads(t) for t in r.stdout.decode('utf-8').splitlines() if t.strip()]
    result={t['id']:t for t in records}
    must(len(result)==len(records)==len(req)-1,'Unexpected JSON-RPC replies')
    return result
def compare(r,catalog):
    tools=r[2]['result']['tools']
    ref=json.loads((P/'09-data'/(catalog+'.tools.json')).read_bytes())
    def mapped(rows):return {x['name']:x['inputSchema'] for x in rows}
    must(len(tools)==len(ref) and mapped(tools)==mapped(ref),catalog+' schema mismatch')
    print('PASS',catalog,len(ref))
def execute(exe,root):
    r=invoke(exe,root,['--meeting-mcp'],[])
    compare(r,'meeting')
    compare(invoke(exe,root,['--glossary-mcp'],[]),'glossary')
    ro=['--meeting-mcp','--read-only']
    a=invoke(exe,root,ro,[('list_meetings',{'query':'新品设计评审'}),('get_meeting_statistics',{}),('rename_meeting',{})])
    compare(a,'readonly')
    m,=a[3]['result']['structuredContent']['meetings']
    counts=a[4]['result']['structuredContent']['totals']
    must(counts['meetings']==1 and abs(counts['duration_seconds']-28)<.05,'statistics')
    must(a[5].get('error') or a[5].get('result',{}).get('isError'),'unavailable method unexpectedly accepted')
    opts=dict(meeting_id=m['id'],model='senseVoice')
    b=invoke(exe,root,ro,[('get_meeting_transcript',dict(opts,offset=4,limit=1)),('get_meeting_timeline',opts)])
    data=b[3]['result']['structuredContent']
    row,=data['segments']
    must(data['total']==8 and row['reference']=='[00:12 T5]' and '许宁' in row['text'] and row['speaker']=='林晨','T5')
    must(len(b[4]['result']['structuredContent']['entries'])==3,'timeline')
    print('PASS statistics, page, T5, three markers and invalid write rejection')
if __name__=='__main__':
    ap=argparse.ArgumentParser()
    ap.add_argument('qa_executable',type=Path)
    ap.add_argument('--prepared-lab',type=Path,help='Only a disposable imported Windows library, named Shengji-QA-*')
    args=ap.parse_args()
    exe=args.qa_executable.resolve(strict=True)
    if args.prepared_lab:
        folder=args.prepared_lab.resolve(strict=True)
        must(folder.name.startswith('Shengji-QA-'),'Expected a disposable QA folder')
        execute(exe,folder)
    else:
        with tempfile.TemporaryDirectory(prefix='Shengji-QA-')as d:
            root=Path(d)
            shutil.copytree(P/'15-fixtures/Mac-Example',root,dirs_exist_ok=True)
            execute(exe,root)
