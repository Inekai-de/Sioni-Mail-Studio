// Large mail and print documents cross the WebView boundary in frames. The
// transfer belongs to a single WebView, may not survive a lock, and is parsed
// only after the final frame. Normal commands retain the previous wire format.
use serde_json::Value;
#[derive(Default)]
pub(crate) struct RequestFrames {
    body: Option<(i64, u64, String)>,
}
impl RequestFrames {
    pub fn push(&mut self, input: &str, epoch: u64) -> Result<Option<Value>,i64> {
        if !input.starts_with('~') {
            self.body=None;
            return serde_json::from_str(input).map(Some).map_err(|_|0);
        }
        let (head,data)=input.split_once(':').ok_or(0)?;
        let ticket=head.get(2..).and_then(|s|s.parse::<i64>().ok()).filter(|v|*v>0).ok_or(0)?;
        let flag=head.as_bytes()[1];
        if flag==b'+' {self.body=Some((ticket,epoch,String::new()));}
        let (t,e,buffer)=self.body.as_mut().ok_or(ticket)?;
        if *t!=ticket || *e!=epoch || !matches!(flag,b'+'|b'.'|b'-') {
            self.body=None;
            return Err(ticket);
        }
        if buffer.try_reserve(data.len()).is_err(){self.body=None;return Err(ticket);}
        buffer.push_str(data);
        if flag!=b'-' {return Ok(None);}
        let (_,_,json)=self.body.take().ok_or(ticket)?;
        let value:Value=serde_json::from_str(&json).map_err(|_|ticket)?;
        if value["ticket"].as_i64()!=Some(ticket) {return Err(ticket);}
        Ok(Some(value))
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn frames_reject_interleaving_and_lock_changes(){
        let mut f=RequestFrames::default();
        assert_eq!(f.push("~+4:{",1),Ok(None));
        assert_eq!(f.push("~-5:}",1),Err(5));
        assert_eq!(f.push("~+4:{",1),Ok(None));
        assert_eq!(f.push("~-4:}",2),Err(4));
        assert_eq!(f.push("~+5:{\"ticket\":5,",2),Ok(None));
        assert_eq!(f.push("~.5:\"text\":\"Ankündigung",2),Ok(None));
        assert_eq!(f.push("~-5: 📦\"}",2).unwrap().unwrap()["text"],"Ankündigung 📦");
        assert_eq!(f.push("~+7:{\"ticket\":4",2),Ok(None));
        assert_eq!(f.push("~-7:}",2),Err(7));
    }
}
