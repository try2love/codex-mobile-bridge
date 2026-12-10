package io.github.try2love.codexbridge;

/** Coalesces default-network changes, independently of self-hosted route selection. */
final class CloudNetworkRecovery {
 private String network;
 private boolean validated,handledValidated;
 private int transports,handledTransports;
 private long generation,handled=-1;
 boolean available(String value){
  if(value.equals(network))return false;
  network=value;validated=false;transports=0;generation++;return true;
 }
 boolean lost(String value){
  if(!value.equals(network))return false;
  network=null;validated=false;generation++;return true;
 }
 boolean capabilities(String value,boolean ready){return capabilities(value,ready,transports);}
 boolean capabilities(String value,boolean ready,int kind){
  if(!value.equals(network)||ready==validated&&kind==transports)return false;
  validated=ready;transports=kind;return true;
 }
 boolean consume(){
  if(network==null)return false;
  boolean recover=handled>=0&&(handled!=generation||validated&&!handledValidated||transports!=handledTransports);
  handled=generation;handledValidated=validated;handledTransports=transports;return recover;
 }
}
