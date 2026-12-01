//! The only varying data in a matched request. Evaluate each owned package on
//! the same appraisals unless the owner explicitly chose its historical baseline
//! as the common-response control. Option appraisals stay fixed even then.
use super::paused::Route;
use crate::neural::{failure, Result};
use crate::persona_model::{Appraisal, Evaluation, FeatureContract, ModelPackage};
use serde_json::{json, Value};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::neural) enum Condition {
    Active,
    Candidate,
    Omitted,
    Contextual,
    OwnBaseline,
}

impl Condition {
    pub(in crate::neural) fn name(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Candidate => "candidate",
            Self::Omitted => "no_character",
            Self::Contextual => "contextual",
            Self::OwnBaseline => "own_baseline",
        }
    }

    pub(in crate::neural) fn package<'a, T>(
        self,
        active: &'a T,
        candidate: Option<&'a T>,
    ) -> Result<Option<&'a T>> {
        match self {
            Self::Omitted => Ok(None),
            Self::Candidate => candidate
                .map(Some)
                .ok_or_else(|| failure("Missing comparison candidate")),
            _ => Ok(Some(active)),
        }
    }
}

pub(in crate::neural) struct Numerics {
    pub(in crate::neural) evaluation: Option<Evaluation>,
    pub(in crate::neural) option_inclinations: Option<Value>,
}

impl Numerics {
    pub(super) fn evaluate(
        condition: Condition,
        contract: &FeatureContract,
        package: Option<&ModelPackage>,
        common: &Appraisal,
        routes: &[Route],
    ) -> Result<Self> {
        if (condition == Condition::Omitted) != package.is_none() {
            return Err(failure("Numerical comparison arm and package differ"));
        }
        let Some(p) = package else {
            return Ok(Self {
                evaluation: None,
                option_inclinations: None,
            });
        };
        let baseline = Appraisal::default();
        let common = if condition == Condition::OwnBaseline {
            &baseline
        } else {
            common
        };
        let evaluation = p.evaluate(contract, common).map_err(failure)?;
        let mut conditional = Vec::new();
        for r in routes {
            let e = p.evaluate(contract, &r.appraisal).map_err(failure)?;
            conditional.push(json!({"option":r.option,"inclinations":e.inclinations()}));
        }
        Ok(Self {
            evaluation: Some(evaluation),
            option_inclinations: (!conditional.is_empty()).then_some(Value::Array(conditional)),
        })
    }

    pub(in crate::neural) fn data(&self, fixed: &Value) -> Value {
        let mut data = fixed.clone();
        if let Some(e) = &self.evaluation {
            data["character"] = json!(e.inclinations());
        }
        if let Some(values) = &self.option_inclinations {
            data["option_inclinations"] = values.clone();
        }
        data
    }

    /// Check the retained data and assessment summary, including *absence*,
    /// not merely agreement between the two recorded copies of a wrong vector.
    pub(super) fn verify(&self, model: &Value, input: &Value, arm: &Value) -> Result<()> {
        if let Some(e) = &self.evaluation {
            if *model != e.model
                || arm["evaluation"] != json!(e)
                || input["character"] != json!(e.inclinations())
            {
                return Err(failure("Recorded behavior comparison differs from the numerical evaluation actually supplied"));
            }
        } else if input.get("character").is_some() || !arm["evaluation"].is_null() {
            return Err(failure(
                "Omitted-character arm contains a numerical evaluation",
            ));
        }
        if input.get("option_inclinations") != self.option_inclinations.as_ref()
            || arm.get("option_inclinations") != self.option_inclinations.as_ref()
        {
            return Err(failure("Conditional inclinations differ from the owned package and frozen option appraisals"));
        }
        Ok(())
    }
}
