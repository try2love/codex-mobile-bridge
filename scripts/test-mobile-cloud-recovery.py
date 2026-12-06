#!/usr/bin/env python3
"""Exercise production Android default-network coalescing with synthetic network identities."""
import os
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]
WORK = Path(os.environ.get('BRIDGE_MOBILE_TEST_WORK', ROOT / '.tmp/mobile-cloud-recovery'))
WORK.mkdir(parents=True, exist_ok=True)
source = ROOT / 'mobile/android/src/io/github/try2love/codexbridge/CloudNetworkRecovery.java'
(WORK / 'CloudRecoveryTests.java').write_text(r'''package io.github.try2love.codexbridge;
public class CloudRecoveryTests {
 static void check(boolean value,String message){if(!value)throw new AssertionError(message);}
 public static void main(String[] args){
  CloudNetworkRecovery n=new CloudNetworkRecovery();
  n.available("wifi-a");n.capabilities("wifi-a",true);
  check(!n.consume(),"Initial callback must not reset a connection opened on this network");
  check(!n.available("wifi-a"),"Duplicate availability");check(!n.consume(),"Duplicate dispatch");
  n.available("5g");n.capabilities("5g",true);check(n.consume(),"Wi-Fi to 5G must recover");
  check(!n.lost("wifi-a"),"Late loss cannot retire the new default");check(!n.consume(),"Stale loss must not reconnect");
  n.available("wifi-a");n.capabilities("wifi-a",true);check(n.consume(),"5G to Wi-Fi must recover");
  n.available("wifi-b");n.capabilities("wifi-b",true);check(n.consume(),"Wi-Fi to different Wi-Fi must recover");
  n.available("5g");n.available("wifi-c");n.capabilities("wifi-c",true);check(n.consume(),"Burst changes coalesce to the final network");check(!n.consume(),"Only one recovery per burst");
  n.lost("wifi-c");check(!n.consume(),"No connection attempt while offline");
  n.available("wifi-c");n.capabilities("wifi-c",true);check(n.consume(),"Same network returning after loss must recover");
  n.capabilities("wifi-c",false);check(!n.consume(),"Validation loss is not a new network");
  n.capabilities("wifi-c",true);check(n.consume(),"Restored Internet validation clears failed connection backoff");
  check(!n.capabilities("wifi-c",true),"Repeated capabilities do not reconnect");
  n.capabilities("wifi-c",true,5);check(n.consume(),"VPN transport baseline changes must recover");
  n.capabilities("wifi-c",true,6);check(n.consume(),"Same VPN network ID moving from Wi-Fi to cellular must recover");
  check(!n.capabilities("wifi-c",true,6),"Unchanged transport capabilities cannot cause reconnect churn");
  System.out.println("PASS Android Wi-Fi/5G/default-network recovery, burst coalescing and stale callbacks");
 }
}''')
jdk = Path(os.environ['JAVA_HOME'])
subprocess.run([str(jdk / 'bin/javac'), '-encoding', 'UTF-8', '-d', str(WORK), str(source), str(WORK / 'CloudRecoveryTests.java')], check=True)
subprocess.run([str(jdk / 'bin/java'), '-cp', str(WORK), 'io.github.try2love.codexbridge.CloudRecoveryTests'], check=True)
