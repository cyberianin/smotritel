use crate::{config::Config,hub::{self,Hub},http::Result,telegram::Telegram,discord::Discord};
use std::{thread,time::{Duration,Instant}};
pub fn run(config:&Config)->Result<()> {
    let mut hub=Hub::new(config)?;
    let mut telegram=if hub::token(config,"bot_token",&["BOT_TOKEN","TG_BOT_TOKEN"]).is_empty(){None}else{Some(Telegram::new(config)?)};
    let mut discord=if hub::token(config,"discord_bot_token",&["DISCORD_BOT_TOKEN"]).is_empty(){None}else{Some(Discord::new(config)?)};
    if telegram.is_none()&&discord.is_none(){return Err("MODE=hub requires at least one configured frontend".into());}
    if let Some(t)=&telegram{t.start()?;}
    let ids:Vec<String>=hub.targets.iter().map(|t|t.id.clone()).collect();
    let mut report_at=Instant::now()+hub.report_every;
    let mut check_at=Instant::now();
    loop {
        if let Some(d)=&mut discord{d.drain(&mut hub);}
        if Instant::now()>=report_at {
            for id in &ids {
                let status=hub.status(id);
                if let Some(t)=&telegram{t.report(&hub,id,&status);}
                if let Some(d)=&discord{
                    let title=hub.tr("Scheduled report","Плановый отчёт");
                    let text=match &status{Ok(v)=>format!("{title}: {}",hub::format_status(v)),Err(_)=>format!("{title}: {id}: unavailable")};
                    d.broadcast(&text);
                }
            }
            report_at=Instant::now()+hub.report_every;
        }
        if let Some(interval)=hub.check_every {
            if Instant::now()>=check_at {
                for id in &ids {
                    if let Some(alert)=hub.check(id){
                        if let Some(t)=&telegram{t.alert(id,&alert);}
                        if let Some(d)=&discord{d.broadcast(&alert);}
                    }
                }
                check_at=Instant::now()+interval;
            }
        }
        let deadline=if hub.check_every.is_some(){report_at.min(check_at)}else{report_at};
        let wait=deadline.saturating_duration_since(Instant::now()).as_secs().min(if discord.is_some(){2}else{20});
        if let Some(t)=&mut telegram{
            if let Err(e)=t.poll(&mut hub,wait){eprintln!("Telegram polling failed: {e}");thread::sleep(Duration::from_secs(2));}
        }else{thread::sleep(Duration::from_millis(250));}
    }
}
