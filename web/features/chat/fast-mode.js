'use strict';
class FastModeControl {
  constructor({root,input}){
    Object.assign(this,{root,input});this.reset();
    input.onchange=()=>{this.dirty=true;this.render();};
  }
  reset(){this.catalog=null;this.view=null;this.model=null;this.dirty=false;this.busy=false;this.render();}
  open(catalog,view,model,pending){this.catalog=catalog;this.view=view;this.select(model,pending);}
  select(model,pending){
    this.model=Array.isArray(this.catalog?.models)?this.catalog.models.find(m=>m.id===model):null;
    this.dirty=this.available()&&typeof pending==='boolean';
    if(this.dirty)this.input.checked=pending;
    this.render();
  }
  sync(view){this.view=view;this.render();}
  setBusy(value){this.busy=value;this.render();}
  available(){return this.catalog?.fastMode?.allowed===true&&this.view?.provider===(this.catalog.fastMode.provider||'openai')&&!!this.model?.fastTier;}
  payload(){return this.available()&&this.dirty?{fastMode:this.input.checked}:{};}
  static tier(view,catalog,model){
    if(view&&'serviceTier' in view)return view.serviceTier;
    if(catalog&&'currentServiceTier' in catalog)return catalog.currentServiceTier;
    return catalog?.fastMode?.defaultServiceTier??model?.defaultServiceTier;
  }
  static isFast(tier,model){
    return tier==='fast'||tier==='priority'||(!!model?.fastTier&&tier===model.fastTier);
  }
  // Only the applied session tier (or a verified inherited default) belongs in the toolbar.
  static mark(button,view,catalog){
    const model=catalog?.models?.find(row=>row.id===view?.model);
    const inherited=model?.fastTier&&catalog.fastMode?.allowed===true&&view?.provider===(catalog.fastMode.provider||'openai');
    const tier=this.tier(view,inherited?catalog:null,inherited?model:null);
    const fast=!!view?.model&&this.isFast(tier,model);
    button.toggleAttribute?.('data-fast',fast);
    return fast;
  }
  render(){
    this.root.hidden=!this.available();this.input.disabled=this.busy||!this.view?.connected;
    if(this.root.hidden)return;
    const tier=FastModeControl.tier(this.view,this.catalog,this.model);
    const fast=FastModeControl.isFast(tier,this.model),other=tier!=null&&!['default','standard'].includes(tier)&&!fast;
    if(!this.dirty){this.input.checked=fast;this.input.indeterminate=other;}
    else this.input.indeterminate=false;
  }
}
if(typeof module!=='undefined')module.exports={FastModeControl};
