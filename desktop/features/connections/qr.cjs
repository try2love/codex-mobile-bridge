'use strict';
// Local rendering only. Do not send the bearer URL to a QR image service.
function qrImage(url){
  const QRCode=require('qrcode');
  return QRCode.toDataURL(url,{type:'image/png',errorCorrectionLevel:'M',margin:4,width:320});
}
async function pairingImage(grant){
  const {url,...status}=grant;
  return {...status,image:await qrImage(url)};
}
module.exports={pairingImage,qrImage};
