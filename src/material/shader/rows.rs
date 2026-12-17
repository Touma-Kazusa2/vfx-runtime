use super::{InstancePlan, ShaderLayout};
use crate::material::{Draw, Revision};
use std::{ops::Range, sync::Arc};

/// 按着色器的实际步长存储多行实例数据。行号从 0 开始，与 instance_at(index) 一致。
#[derive(Debug)]
pub struct InstanceBuffer {
    plan: Arc<InstancePlan>,
    bytes: Vec<u8>,
    checked: Option<Revision>,
    dirty: Vec<Range<usize>>,
}

impl ShaderLayout {
    /// 创建可重复使用的上传缓冲。首次绘制前需要为每个使用中的行调用 write。
    pub fn instance_buffer(&self, rows: u32) -> Result<InstanceBuffer, String> {
        let len = (self.instance_stride() as usize)
            .checked_mul(rows as usize)
            .ok_or("instance buffer size overflow")?;
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(len).map_err(|e| e.to_string())?;
        bytes.resize(len, 0);
        Ok(InstanceBuffer {
            plan: self.instances.clone(),
            bytes,
            checked: None,
            dirty: Vec::new(),
        })
    }
}

impl InstanceBuffer {
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// 写入实际需要的分量。行可能重新分配给不同实例，故以目标字节判定是否需要上传。
    pub fn write<P>(&mut self, index: u32, draw: &Draw<'_, P>) -> Result<bool, String> {
        let stride = self.plan.row.size as usize;
        if stride == 0 || index as usize >= self.bytes.len() / stride {
            return Err(format!("instance row {index} is out of range"));
        }
        if self.checked != Some(draw.revision) {
            if !self.plan.matches(draw.layout) {
                return Err("instance layout changed, rebuild the instance buffer".into());
            }
            self.checked = Some(draw.revision);
        }
        if self.plan.columns.len() != self.plan.row.fields.len()
            && let Some((key, _)) = draw
                .overridden_slots()
                .map(|slot| &self.plan.columns[slot])
                .find(|(_, per_row)| !*per_row)
        {
            return Err(format!(
                "{}: override requires a wider batch layout",
                key.name()
            ));
        }
        let start = index as usize * stride;
        let row = &mut self.bytes[start..start + stride];
        let mut changed = false;
        for field in &self.plan.row.fields {
            let value = &draw.instance_values[field.source_index];
            let offset = field.offset as usize;
            let dst = &mut row[offset..offset + field.size as usize];
            for (word, n) in dst.as_chunks_mut::<4>().0.iter_mut().zip(value) {
                let new = n.to_le_bytes();
                if *word != new {
                    word.copy_from_slice(&new);
                    changed = true;
                }
            }
        }
        if changed {
            // The usual sequential batch produces just one range, with no sort or reallocation.
            if let Some(last) = self.dirty.last_mut()
                && last.end == start
            {
                last.end += stride;
            } else {
                self.dirty.push(start..start + stride);
            }
        }
        Ok(changed)
    }

    /// 将变化的行合并为不重叠的字节区间，提交后清除记录。返回上传字节数。
    pub fn flush(&mut self, mut upload: impl FnMut(u64, &[u8])) -> usize {
        self.dirty.sort_unstable_by_key(|r| r.start);
        let mut ranges = self.dirty.drain(..);
        let Some(mut current) = ranges.next() else {
            return 0;
        };
        let mut total = 0;
        for next in ranges {
            if next.start <= current.end {
                current.end = current.end.max(next.end);
            } else {
                total += current.len();
                upload(current.start as u64, &self.bytes[current]);
                current = next;
            }
        }
        total += current.len();
        upload(current.start as u64, &self.bytes[current]);
        total
    }
}
