from studio_workflows import check
import sys,tempfile
from pathlib import Path
def run(p,*args):
 p.locator('.mailrow').first.wait_for()
 print(p.evaluate('''() => {
  const size=56000, samples=[];
  const id=state.list[0].id;
  Deletion.setMode(true);
  state.list=Array.from({length:size},(_,i)=>({id:id+i}));
  Deletion.single(id);
  for(let n=0;n<21;n++){
   const start=performance.now();
   Deletion.toggle(id+size-1,true);
   const elapsed=performance.now()-start;
   if(state.checked.size!==size||state.list.some(m=>!state.checked.has(m.id)))throw Error('missing');
   Deletion.toggle(id+1,true);
   if(state.checked.size!==2)throw Error('shrink');
   if(n)samples.push(elapsed);
  }
  samples.sort((a,b)=>a-b);
  return {size,repetitions:samples.length,medianMs:(samples[9]+samples[10])/2,maxMs:samples.at(-1)};
 }'''))
with tempfile.TemporaryDirectory() as tmp:check(sys.argv[1],sys.argv[2],Path(tmp),run)
