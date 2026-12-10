import json
import os
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile
import time
import unittest
import uuid
from unittest.mock import patch

from bridge.features.terminals.manager import CommandJob, RemoteCommandJob, TerminalManager, TerminalSessionMissing, TerminalProjectUnavailable, MAX_OUTPUT


class TerminalTests(unittest.TestCase):
    def setUp(self):
        self.temp=tempfile.TemporaryDirectory(dir=Path(__file__).resolve().parents[1]/'.tmp');self.root=Path(self.temp.name);self.manager=TerminalManager()
    def tearDown(self):
        self.manager.close();self.temp.cleanup()
    def identifier(self):return str(uuid.uuid4())
    def test_missing_session_has_typed_error(self):
        with self.assertRaises(TerminalSessionMissing):
            self.manager.session('owner','thread',self.identifier())
    def python_command(self, source):
        script = self.root / (self.identifier() + '.py')
        script.write_text(source, encoding='utf-8')
        args = [sys.executable, '-u', str(script)]
        return subprocess.list2cmdline(args) if os.name == 'nt' else shlex.join(args)
    def test_output_exit_and_cwd(self):
        command=self.python_command("import os,sys;sys.stdout.buffer.write((os.getcwd()+'\\n你好\\n').encode('utf-8'));sys.exit(7)")
        key=self.identifier();self.manager.start('owner','thread',key,self.root,command)
        job=self.manager.get('owner','thread',key);self.assertTrue(job.done.wait(5));result=job.read()
        self.assertIn(str(self.root),result['output']);self.assertIn('你好',result['output']);self.assertEqual(result['exitCode'],7)
        self.assertEqual(job.read(result['cursor'])['output'],'')
    def test_start_idempotent_and_scoped(self):
        key=self.identifier();command=self.python_command("with open('runs.txt','ab') as f:f.write(b'run\\n')")
        self.manager.start('owner','thread',key,self.root,command)
        self.manager.get('owner','thread',key).done.wait(5)
        self.manager.start('owner','thread',key,self.root,command)
        self.assertEqual((self.root/'runs.txt').read_text(),'run\n')
        with self.assertRaises(ValueError):self.manager.start('owner','thread',key,self.root,'echo changed')
        for owner,thread in [('other','thread'),('owner','other')]:
            with self.assertRaises(KeyError):self.manager.get(owner,thread,key)
    def test_output_limit_and_incremental_unicode(self):
        job=CommandJob(self.root,self.python_command("import sys;sys.stdout.buffer.write(('中'*300000).encode('utf-8'))"))
        self.assertTrue(job.done.wait(8));result=job.read()
        self.assertEqual(len(result['output']),MAX_OUTPUT);self.assertTrue(result['reset']);self.assertTrue(result['truncated']);self.assertNotIn('�',result['output'])
    def test_stop_and_gateway_close(self):
        command=self.python_command('import time;time.sleep(90)')
        key=self.identifier();self.manager.start('owner','thread',key,self.root,command)
        job=self.manager.get('owner','thread',key);job.stop();self.assertTrue(job.done.wait(4));self.assertFalse(job.read()['running'])
        key=self.identifier();self.manager.start('owner','thread',key,self.root,command);job=self.manager.get('owner','thread',key)
        self.manager.close();self.assertTrue(job.done.is_set())
    def test_invalid_command_and_parallel_limit(self):
        for command in ('','\0',None,'x'*16001):
            with self.assertRaises(ValueError):self.manager.start('owner','thread',self.identifier(),self.root,command)
        command=self.python_command('import time;time.sleep(90)')
        for _ in range(4):self.manager.start('owner','thread',self.identifier(),self.root,command)
        with self.assertRaises(ValueError):self.manager.start('owner','thread',self.identifier(),self.root,'echo no')
    def test_timeout(self):
        with patch('bridge.features.terminals.manager.MAX_SECONDS',.05):
            job=CommandJob(self.root,self.python_command('import time;time.sleep(90)'));self.assertTrue(job.done.wait(4));self.assertIn('上限',job.read()['message'])
    def test_remote_protocol_output_and_stop(self):
        original=subprocess.Popen
        def launch(args,**kwargs):
            self.assertEqual(args[:2],['ssh','-T']);self.assertIn('StrictHostKeyChecking=yes',args)
            return original([sys.executable,'-u','-c',shlex.split(args[-1])[-1]],**kwargs)
        with patch('bridge.features.terminals.manager.subprocess.Popen',side_effect=launch):
            job=RemoteCommandJob('fixture',self.root,self.python_command("import time;print('remote',flush=True);time.sleep(90)"))
            deadline=time.monotonic()+5
            while not job.read()['output'] and time.monotonic()<deadline:time.sleep(.02)
            self.assertIn('remote',job.read()['output']);job.stop();self.assertTrue(job.done.wait(5))
    def test_remote_normal_exit_reaps_transport_cleanly(self):
        original=subprocess.Popen
        with patch('bridge.features.terminals.manager.subprocess.Popen', side_effect=lambda args,**kwargs:original([sys.executable,'-u','-c',shlex.split(args[-1])[-1]],**kwargs)):
            job=RemoteCommandJob('fixture',self.root,self.python_command("import sys;sys.stdout.write('completed')"))
            self.assertTrue(job.done.wait(5));self.assertEqual(job.code,0)
            self.assertEqual(job.process.returncode,0);self.assertEqual(job.read()['output'],'completed')

    def test_remote_disconnect_cleans_command(self):
        import bridge.features.terminals.manager as terminal
        source=Path(terminal.__file__).read_text(encoding='utf-8')+"\nserve_remote("+repr(str(self.root))+", "+repr(self.python_command('import time;time.sleep(90)'))+")"
        process=subprocess.Popen([sys.executable,'-u','-c',source],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE)
        event=json.loads(process.stdout.readline());self.assertTrue(event['running']);process.stdin.close()
        process.wait(timeout=5);process.stdout.close();process.stderr.close();self.assertEqual(process.returncode,0)


import test_bridge as support
class TerminalHttpTests(unittest.TestCase):
    setUpClass = classmethod(support.HttpTests.setUpClass.__func__)
    setUp = support.HttpTests.setUp
    tearDown = support.HttpTests.tearDown
    request = support.HttpTests.request
    login = support.HttpTests.login
    def test_explicit_home_is_scoped_to_info_or_open_and_keeps_auth_csrf(self):
        path='/api/sessions/'+support.THREAD+'/terminal'
        auth=self.login();calls=[]
        self.server.bridge.terminal=lambda thread,owner,action,params:calls.append((thread,owner,action,params)) or {'cwd':'/verified-home'}
        self.assertEqual(self.request('GET',path+'?directory=home')[0],401)
        self.assertEqual(self.request('GET',path+'?directory=home',headers=auth)[0],200)
        self.assertEqual(calls[-1][2],'info')
        self.assertEqual(calls[-1][3]['directory'],'home')
        body={'action':'open','id':str(uuid.uuid4()),'cols':80,'rows':24,'directory':'home'}
        self.assertEqual(self.request('POST',path,body,{'Cookie':auth['Cookie']})[0],403)
        self.assertEqual(self.request('POST',path,body,{**auth,'Origin':'https://evil.example'})[0],403)
        self.assertEqual(self.request('POST',path,body,auth)[0],200)
        self.assertEqual(calls[-1][3]['directory'],'home')
        for change in ({'directory':'/arbitrary'}, {'directory':None}, {'cwd':'/arbitrary'}, {'action':'start'}):
            self.assertEqual(self.request('POST',path,{**body,**change},auth)[0],400)
        for query in ('directory=/arbitrary','directory=home&directory=project','mode=pty&id='+body['id']+'&directory=home'):
            self.assertEqual(self.request('GET',path+'?'+query,headers=auth)[0],400)

    def test_only_verified_missing_project_offers_the_home_recovery_code(self):
        path='/api/sessions/'+support.THREAD+'/terminal';auth=self.login()
        self.server.bridge.terminal=lambda *args: (_ for _ in ()).throw(TerminalProjectUnavailable('聊天项目目录不可用'))
        status,_,body=self.request('GET',path,headers=auth)
        self.assertEqual(status,409);self.assertEqual(body['code'],'terminal_project_unavailable')
        for error,status in [(PermissionError('denied'),403),(ValueError('unsupported'),400),(KeyError('missing chat'),404)]:
            self.server.bridge.terminal=lambda *args: (_ for _ in ()).throw(error)
            result=self.request('GET',path,headers=auth)
            self.assertEqual(result[0],status);self.assertNotIn('code',result[2])

    def test_missing_terminal_has_distinct_code_from_missing_thread(self):
        path='/api/sessions/'+support.THREAD+'/terminal?mode=pty&id='+str(uuid.uuid4())
        auth=self.login()
        self.server.bridge.terminal=lambda *args: (_ for _ in ()).throw(TerminalSessionMissing('terminal gone'))
        status,_,body=self.request('GET',path,headers=auth)
        self.assertEqual(status,404);self.assertEqual(body['code'],'terminal_missing')
        self.server.bridge.terminal=lambda *args: (_ for _ in ()).throw(KeyError('thread gone'))
        status,_,body=self.request('GET',path,headers=auth)
        self.assertEqual(status,404);self.assertNotIn('code',body)
    def test_terminal_auth_csrf_and_method(self):
        path='/api/sessions/'+support.THREAD+'/terminal'
        self.assertEqual(self.request('GET',path)[0],401)
        auth=self.login();calls=[]
        self.server.bridge.terminal=lambda thread,owner,action,params:calls.append((thread,owner,action,params)) or {'ok':True}
        self.assertEqual(self.request('GET',path,headers=auth)[0],200);self.assertEqual(calls[-1][2],'info')
        body={'action':'start','id':str(uuid.uuid4()),'command':'echo fixture'}
        self.assertEqual(self.request('POST',path,body,{'Cookie':auth['Cookie']})[0],403)
        self.assertEqual(self.request('POST',path,body,{**auth,'Origin':'https://evil.example'})[0],403)
        self.assertEqual(self.request('POST',path,{**body,'cwd':'/outside'},auth)[0],400)
        self.assertEqual(self.request('POST',path,body,auth)[0],200);self.assertEqual(calls[-1][2],'start')
        self.assertEqual(self.request('GET',path+'?host=wrong',headers=auth)[0],404)
        for body in ({'action':'open','id':str(uuid.uuid4()),'cols':80,'rows':24},
                     {'action':'input','id':str(uuid.uuid4()),'inputId':str(uuid.uuid4()),'data':'pwd\r'},
                     {'action':'resize','id':str(uuid.uuid4()),'cols':100,'rows':30},
                     {'action':'close','id':str(uuid.uuid4())}):
            self.assertEqual(self.request('POST',path,body,{'Cookie':auth['Cookie']})[0],403)
            self.assertEqual(self.request('POST',path,body,auth)[0],200)
            self.assertEqual(calls[-1][2],body['action'])
        self.assertEqual(self.request('GET',path+'?mode=pty&id='+str(uuid.uuid4()),headers=auth)[0],200)
        self.assertEqual(calls[-1][2],'poll')
        self.assertEqual(self.request('GET',path+'?mode=pty&id='+str(uuid.uuid4())+'&waitMs=1000',headers=auth)[0],200)
        self.assertEqual(calls[-1][3]['waitMs'],1000)
        body={'action':'complete','id':str(uuid.uuid4()),'text':'ls path','selectionStart':7}
        self.assertEqual(self.request('POST',path,body,auth)[0],200)
        self.assertEqual(calls[-1][2],'complete')
        self.assertEqual(calls[-1][3]['text'],'ls path')
