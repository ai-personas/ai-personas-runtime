//! The only varying data in a matched request. Evaluate each owned package on
//! the *same* common and option appraisals. The omitted arm gets neither field.
use super::paused::Route;
use crate::neural::{failure, Result};
use crate::persona_model::{Appraisal, Evaluation, FeatureContract, ModelPackage};
use serde_json::{json, Value};

pub(in crate::neural) struct Numerics {
    pub(in crate::neural) evaluation: Option<Evaluation>,
    pub(in crate::neural) option_inclinations: Option<Value>,
}

impl Numerics {
    pub(super) fn evaluate(
        contract: &FeatureContract,
        package: Option<&ModelPackage>,
        common: &Appraisal,
        routes: &[Route],
    ) -> Result<Self> {
        let Some(p) = package else {
            return Ok(Self {
                evaluation: None,
                option_inclinations: None,
            });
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
