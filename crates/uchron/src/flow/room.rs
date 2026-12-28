//! Where an agent lives that is not to be trusted: a machine of its own without any network device, for as long as one exam.
//! It is root in there and may do what it likes. Nobody can be reached from it, and nobody reaches it, but uchron through
//! virtax. What it is told and says goes through one command, and what it asks its model through another.

use super::exam::Exam;
use crate::{
    Res,
    relay::{ANSWER, Model, Relay},
};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::task::JoinHandle;

/// How long the agent may think about one answer, and how much it may say then.
const PATIENCE: Duration = Duration::from_secs(900);
/// How long the helper beside it may take to listen.
const LISTENS: Duration = Duration::from_secs(20);
/// Where its files are, and where it runs.
const HOME: &str = "/root/agent";
const HELPER: &str = "uchron-room";
/// Where the model seems to be, from inside.
const PORT: u16 = 8080;

/// What the machine is made of, and what the agent in it may use.
pub struct Plan {
    image: String,
    /// The command that reads a text and writes its answer.
    agent: String,
    with: Vec<PathBuf>,
    model: Option<Model>,
    asks: u64,
    /// Where it is written down how often it asked, when that counts for longer than this exam.
    tally: Option<PathBuf>,
    dir: PathBuf,
}

impl Plan {
    pub fn read(v: &Value) -> Res<Self> {
        let word = |k: &str| v[k].as_str().filter(|s| !s.is_empty()).map(String::from);
        let mut model = word("model").map(|at| Model::new(&at, word("key").map(PathBuf::from))).transpose()?;
        if let Some(model) = &mut model {
            model.name = word("model_name");
            model.longest = v["longest"].as_u64().unwrap_or(ANSWER);
            if model.name.is_none() {
                return Err("an agent does not choose its model itself: say which".into());
            }
        }
        Ok(Plan {
            image: word("image").ok_or("a room needs an image")?,
            agent: word("agent").ok_or("a room needs somebody to live in it")?,
            with: v["with"].as_array().into_iter().flatten().filter_map(Value::as_str).map(PathBuf::from).collect(),
            model,
            asks: v["asks"].as_u64().unwrap_or(0),
            tally: word("tally").map(PathBuf::from),
            dir: word("dir").ok_or("what the agent says has to be kept somewhere")?.into(),
        })
    }
}

pub struct Room {
    id: String,
    agent: String,
    model: Option<(Arc<Relay>, JoinHandle<()>)>,
}

impl Drop for Room {
    fn drop(&mut self) {
        if let Some((relay, carries)) = &self.model {
            relay.close();
            carries.abort();
        }
    }
}

impl Exam {
    /// Gives the agent a machine of its own. It goes when the exam does, whatever ends that.
    pub async fn open_room(&mut self, plan: &Plan) -> Res<()> {
        let (name, virt) = (self.flow.next_name("room"), &self.flow.virt);
        let id = virt.without_a_net(&plan.image, &name).await?;
        for file in &plan.with {
            let called = file.file_name().and_then(|n| n.to_str()).ok_or("a file for the agent needs a name")?;
            let bytes = tokio::fs::read(file).await.map_err(|e| format!("{}: {e}", file.display()))?;
            virt.put(&id, HOME, called, &bytes).await?;
        }
        virt.exec(&id, &format!("mkdir -p {HOME}"), None).await?;
        let mut model = None;
        if let Some(at) = &plan.model {
            let beside = std::env::current_exe()?.with_file_name(HELPER);
            let helper = tokio::fs::read(&beside).await.map_err(|e| format!("{}: {e}", beside.display()))?;
            virt.put(&id, "/usr/local/bin", HELPER, &helper).await?;
            virt.exec(&id, &format!("chmod 755 /usr/local/bin/{HELPER}"), None).await?;
            let secrets = self.secrets.clone();
            let clean = move |v: &mut Value| secrets.lock().unwrap_or_else(|e| e.into_inner()).clean_question(v);
            let relay = Relay::new(at.clone(), plan.asks, plan.tally.clone(), &plan.dir.join("asks"), clean)?;
            let (say, heard) = virt.line(&id, &[&format!("/usr/local/bin/{HELPER}"), &PORT.to_string()]).await?;
            let carries = relay.clone();
            let task = tokio::spawn(async move {
                if let Err(e) = carries.serve(heard, say).await {
                    eprintln!("uchron: an agent's line to its model ended: {e}");
                }
            });
            let listens = tokio::time::timeout(LISTENS, relay.listens()).await;
            model = Some((relay, task));
            if listens.is_err() {
                return Err(format!("{HELPER} does not listen beside the agent").into());
            }
        }
        self.room = Some(Room { id, agent: plan.agent.clone(), model });
        Ok(())
    }

    /// Tells the agent a text, and gives its answer, or why there is none.
    pub async fn ask(&self, text: &str) -> Value {
        let Some(room) = &self.room else { return json!({"error": "nobody lives here"}) };
        let mut env = Vec::new();
        let at = format!("http://127.0.0.1:{PORT}");
        if room.model.is_some() {
            env.extend([
                ("UCHRON_MODEL", at.as_str()),
                ("ANTHROPIC_BASE_URL", at.as_str()),
                ("ANTHROPIC_API_KEY", "none"),
            ]);
        }
        let asked = self.flow.virt.tell(&room.id, &room.agent, HOME, &env, text.as_bytes());
        let broken = async {
            match &room.model {
                Some((relay, _)) => relay.breaks().await,
                None => std::future::pending().await,
            }
        };
        let asked = tokio::select! {
            asked = tokio::time::timeout(PATIENCE, asked) => asked,
            () = broken => Ok(Err("it was stopped".into())),
        };
        let mut answer = match asked {
            Err(_) => json!({"error": "it did not answer in time"}),
            Ok(Err(e)) => json!({"error": e.to_string()}),
            Ok(Ok((Some(0), said, _))) => json!({"said": said}),
            Ok(Ok((code, _, complains))) => {
                let last: String = complains.trim().lines().last().unwrap_or("").chars().take(300).collect();
                json!({"error": match code {
                    Some(code) => format!("it ended with {code}: {last}"),
                    None => format!("its machine ended before it did. {last}").trim_end().to_string(),
                }})
            }
        };
        if let Some((relay, _)) = &room.model {
            if relay.broken() {
                answer = json!({"error": "something in its machine spoke on the line to its model as nobody should"});
            }
            answer["model"] = relay.told();
        }
        answer
    }
}
