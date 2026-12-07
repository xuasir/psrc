use crate::error::{AppError, AppResult};

/// 原生配置可能部分应用；任一步失败均恢复旧配置，落盘由原子写入保证。
pub(super) fn commit<T>(
    previous: &T,
    next: &T,
    mut apply: impl FnMut(&T) -> AppResult<()>,
    persist: impl FnOnce(&T) -> AppResult<()>,
    rollback_failed: impl FnOnce(),
) -> AppResult<()> {
    let result = apply(next).and_then(|_| persist(next));
    if let Err(error) = result {
        if apply(previous).is_err() {
            rollback_failed();
            return Err(AppError::Internal(format!(
                "配置应用失败，恢复原生配置失败，串流正在结束：{error}"
            )));
        }
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_storage_restores_the_native_configuration() {
        let mut applied = Vec::new();
        let result = commit(
            &1,
            &2,
            |value| {
                applied.push(*value);
                Ok(())
            },
            |_| Err(AppError::Internal("disk full".into())),
            || panic!("rollback succeeds"),
        );
        assert!(result.is_err());
        assert_eq!(applied, [2, 1]);
    }
    #[test]
    fn partial_native_failure_rolls_back_and_skips_storage() {
        let mut applied = Vec::new();
        let result = commit(
            &1,
            &2,
            |value| {
                applied.push(*value);
                if *value == 2 {
                    Err(AppError::Internal("audio device disappeared".into()))
                } else {
                    Ok(())
                }
            },
            |_| panic!("native application failed"),
            || panic!("rollback succeeds"),
        );
        assert!(result.is_err());
        assert_eq!(applied, [2, 1]);
    }
}
