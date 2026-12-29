export async function dispatch(call:any) {
  if(call.op==='nativediagrams.metadata') {
    const {createDiagramTool}=await import('../../../packages/gateway/src/tools/diagram-tools.ts');
    return JSON.parse(JSON.stringify([createDiagramTool()]));
  }
  if(call.op==='nativediagrams.render') {
    const {createDiagramTool}=await import('../../../packages/gateway/src/tools/diagram-tools.ts');
    const tool=createDiagramTool();return Promise.all(call.values.map((input:any)=>tool.execute(input,{} as any)));
  }
  if(call.op==='nativediagrams.paths') {
    const {PathGuard}=await import('../../../packages/gateway/src/security/path-guard.ts');
    const g=new PathGuard({projectRoot:call.root,deniedPaths:call.denied,checkSymlinks:call.checkSymlinks});
    const results=[];
    for(const step of call.steps) {
      try {
        const path=step.canonical
          ? await g.validateCanonicalPath(step.target,step.allowMissing===true)
          : step.symlink?await g.validateWithSymlinkCheck(step.target):g.validate(step.target);
        results.push({path,allowed:g.isAllowed(step.target),root:g.projectRoot});
      }catch(e:any) {
        results.push(e.code==='PATH_TRAVERSAL'?{error:e.message,name:e.name,code:e.code,path:e.path,boundary:e.boundary,allowed:g.isAllowed(step.target)}:{error:true});
      }
    }
    return results;
  }
  throw new Error('unknown operation');
}
