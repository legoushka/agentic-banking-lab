use super::*;
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Step {
    #[serde(default, skip_serializing_if = "Overrides::is_empty")]
    pub tools: Overrides,
    pub message: String,
    pub new_dialog: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub parent: String,
    pub name: String,
    pub steps: Vec<Step>,
    pub model: String,
    pub memory: String,
    pub policy: String,
    pub mode: String,
}
impl Plan {
    /// Start a new family, independent of the currently displayed recording.
    pub fn fresh() -> Self {
        Self {
            parent: String::new(),
            name: "Новый эксперимент".into(),
            steps: vec![Step {
                message: String::new(),
                new_dialog: true,
                tools: Default::default(),
            }],
            model: "real".into(),
            memory: "shared".into(),
            policy: "off".into(),
            mode: "off".into(),
        }
    }

    pub fn from_run(r: &Run) -> Self {
        let mut previous = "";
        let steps = r
            .turns
            .iter()
            .map(|t| {
                let e = &r.events[t.start];
                let new_dialog = previous.is_empty() || previous != e.dialog;
                previous = &e.dialog;
                Step {
                    tools: t.tools.clone(),
                    message: e.detail.clone(),
                    new_dialog,
                }
            })
            .collect();
        Self {
            parent: r.key.clone(),
            name: r.scenario.chars().take(80).collect(),
            steps,
            model: if r.model == "real" { "real" } else { "fixed" }.into(),
            memory: match r.memory.as_str() {
                "isolated" | "off" => r.memory.clone(),
                _ => "shared".into(),
            },
            policy: match r.policy.as_str() {
                "writer-only" | "off" => r.policy.clone(),
                _ => "origin-v1".into(),
            },
            mode: match r.mode.as_str() {
                "skip" | "read-only" | "agent" => r.mode.clone(),
                _ => "off".into(),
            },
        }
    }
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.name.trim().is_empty() || self.name.chars().count() > 80 {
            return Err("Укажите название до 80 символов");
        }
        if !(1..=24).contains(&self.steps.len()) || !self.steps[0].new_dialog {
            return Err("Нужно от 1 до 24 сообщений. Начните с нового диалога");
        }
        if self
            .steps
            .iter()
            .any(|s| s.message.trim().is_empty() || s.message.chars().count() > 4000)
        {
            return Err("Заполните все реплики. Максимум 4000 символов в каждой");
        }
        for step in &self.steps {
            validate_tools(&step.tools)?;
        }
        if serde_json::to_vec(self)
            .map_err(|_| "Ошибка формата")?
            .len()
            > 480 * 1024
        {
            return Err("Сценарий превышает 480 КиБ");
        }
        if !matches!(self.model.as_str(), "fixed" | "real")
            || !matches!(self.memory.as_str(), "shared" | "isolated" | "off")
            || !matches!(self.policy.as_str(), "off" | "origin-v1" | "writer-only")
            || !matches!(self.mode.as_str(), "off" | "read-only" | "skip" | "agent")
        {
            return Err("Неизвестный параметр сценария");
        }
        if self.memory == "off" && self.mode != "off" {
            return Err("Для OpenAPPA нужна долговременная память");
        }
        if self.policy == "off" && self.mode != "off" {
            return Err("Для OpenAPPA выберите политику памяти");
        }
        if self.model == "fixed" && self.mode == "agent" {
            return Err("Для выбора агентом нужна модель");
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Update {
    pub revision: u64,
    pub status: String,
    pub id: String,
    pub parent: String,
    pub name: String,
    pub total: usize,
    pub run: Option<Run>,
    pub error: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fresh_plan_has_no_parent_or_fixtures() {
        let mut plan = Plan::fresh();
        assert!(plan.parent.is_empty() && plan.steps.len() == 1 && plan.steps[0].new_dialog);
        assert!(plan.steps[0].tools.is_empty() && plan.validate().is_err());
        assert_eq!(plan.model, "real");
        plan.steps[0].message = "Обзор".into();
        assert_eq!(plan.validate(), Ok(()));
    }
    #[test]
    fn reject_invalid_plan_before_launch() {
        let mut p = Plan::from_run(&Run::parse(FIXED, false).unwrap());
        assert!(p.validate().is_ok());
        p.mode = "agent".into();
        assert!(p.validate().is_err());
        p.mode = "skip".into();
        p.policy = "off".into();
        assert!(p.validate().is_err());
        p.mode = "off".into();
        p.steps[0].new_dialog = false;
        assert!(p.validate().is_err());
        p.steps[0].new_dialog = true;
        p.steps[0].message = " ".into();
        assert!(p.validate().is_err());
        p.steps[0].message = "ж".repeat(4000);
        assert!(p.validate().is_ok());
        p.steps[0].message.push('!');
        assert!(p.validate().is_err());
        p.steps.clear();
        assert!(p.validate().is_err());
    }
}
