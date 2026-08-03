# rust-specimen-chain

科研实验室内部样本链路追踪后端服务。基于 Rust + Axum + SQLite，记录样本从采集、入库、处理、转运到归档的完整流转轨迹，校验位置占用、阻断异常样本归档，并输出完整审计事件。

## 技术栈

- Rust 2021 edition
- Axum 0.7（HTTP 路由与服务）
- SQLx 0.7（异步 SQLite，事务）
- Serde / serde_json（JSON 字段）
- Chrono（RFC3339 时间）
- Tracing / tracing-subscriber（日志）

## 目录结构

```
src/
├── main.rs            # 入口：初始化日志、连接池、监听 18101
├── lib.rs             # 模块导出（供集成测试复用）
├── db.rs              # SQLite 连接池、Schema 初始化、内存数据库
├── error.rs           # 统一错误类型和错误响应格式
├── models.rs          # 实体模型、请求/响应 DTO
├── state_machine.rs   # 样本状态机与转换规则
├── repository.rs      # 数据访问、事务、位置占用、异常阻断、审计写入
└── routes.rs          # /api/v1 路由和处理器
tests/
└── api.rs             # 集成测试
```

## 快速开始

```bash
cargo run
```

服务默认监听 `0.0.0.0:18101`，SQLite 文件为当前目录下的 `specimen_chain.db`。可通过环境变量覆盖：

```bash
DATABASE_URL="sqlite:///var/lib/specimen/chain.db?mode=rwc" cargo run
```

运行测试：

```bash
cargo test
```

## 统一约定

- 接口前缀：`/api/v1`
- 字段命名：`snake_case`
- 时间格式：UTC RFC3339（秒级）
- 错误响应固定结构：

```json
{
  "error_code": "illegal_transition",
  "message": "cannot transition sample from 'collected' to 'archived'",
  "details": {}
}
```

## 数据模型

### batches

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| id | integer | 主键 |
| batch_code | string | 批次编号，唯一 |
| project_name | string | 项目名称 |
| owner_name | string | 负责人 |
| created_at | string | 创建时间 |
| remark | string? | 备注 |

### locations

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| id | integer | 主键 |
| area | string | 区域 |
| freezer_code | string | 冰箱编号 |
| shelf_code | string | 货架编号 |
| slot_code | string | 槽位编号 |

`(area, freezer_code, shelf_code, slot_code)` 唯一。

### samples

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| id | integer | 主键 |
| sample_code | string | 样本编号，唯一 |
| batch_id | integer | 所属批次 |
| sample_type | string | 样本类型 |
| current_status | string | 当前状态 |
| location_id | integer? | 当前位置 |
| last_handled_at | string | 最后处理时间 |

### status_logs

记录每次状态/位置变化。`action=created` 表示登记，`action=change_location` 表示位置变更，其余为业务动作。

### anomaly_marks

异常标记。`active=1` 表示未解除，存在未解除异常的样本禁止归档。

### audit_events

对批次、样本等实体的创建、状态变更、位置变更、异常标记/解除均记录审计事件。

## 状态机

合法状态：

- `collected`
- `stored`
- `processing`
- `transferred`
- `archived`

登记时初始状态只允许 `collected` 或 `stored`，默认 `collected`。允许的关键转换：

| from | to |
| --- | --- |
| collected | stored / processing |
| stored | processing / transferred / archived |
| processing | stored / transferred |
| transferred | stored / processing / archived |

不能跳过关键状态。归档时若存在 active 异常标记将返回 `active_anomaly_blocks_archive`。归档成功后样本 `location_id` 置空，释放位置。

### 状态日志一致性

每次状态更新前，服务会读取该样本最后一条 `status_logs` 记录：

- 若最后一条日志的 `to_status` 与样本 `current_status` 不一致，返回 `status_log_inconsistent`（HTTP 409）。
- 若样本没有任何状态日志，同样返回 `status_log_inconsistent`。

该约束防止历史日志与当前状态自相矛盾。`details` 中会返回 `sample_id`、`current_status` 和 `last_log_to_status`。

## 位置占用规则

同一 `(area, freezer_code, shelf_code, slot_code)` 同一时刻只能有一个未归档样本：

- 登记或批量导入时，如果初始状态为 `stored` 且指定了位置，会校验占用。
- 状态更新或位置变更同样校验目标位置。
- 已归档样本不占用位置，位置可被新样本复用。
- 占用冲突返回 `location_occupied`。
- 已归档样本禁止变更位置，返回 `archived_sample_locked`。

## 归档样本锁定

已归档样本除了禁止变更位置外，也禁止新增 active 异常标记，均返回 `archived_sample_locked`。归档代表样本生命周期结束，不能再追加未解除异常。

## 位置变更审计

`PUT /api/v1/samples/{sample_id}/location` 请求体支持 `reason` 字段。每次位置变更都会写入审计事件，`old_value` / `new_value` 包含当前状态和位置 ID，`reason` 记录变更原因，`operator_name` 记录操作者：

```json
{
  "location_id": 2,
  "operator_name": "Bob",
  "reason": "transfer to shelf 2"
}
```

## 位置详情

`GET /api/v1/locations/{location_id}/current-sample` 返回位置、当前未归档样本以及最近 10 条迁入迁出审计事件，按审计 ID 倒序（最新在前）：

```json
{
  "location": { "id": 1, "area": "A", "freezer_code": "F-1", "shelf_code": "S-1", "slot_code": "SLOT-1" },
  "current_sample": { "id": 10, "sample_code": "S-001", "current_status": "stored", "location_id": 1 },
  "recent_movements": [
    {
      "audit_id": 21,
      "sample_id": 10,
      "sample_code": "S-001",
      "from_location_id": 1,
      "to_location_id": 2,
      "operator_name": "Bob",
      "reason": "transfer to shelf 2",
      "created_at": "2026-08-03T10:00:00Z"
    }
  ]
}
```

若当前位置无未归档样本，`current_sample` 为 `null`。

## API 列表

### 批次

- `POST /api/v1/batches` 创建批次
- `GET /api/v1/batches/{batch_id}` 查询批次

### 位置

- `POST /api/v1/locations` 创建位置
- `GET /api/v1/locations/{location_id}` 查询位置
- `GET /api/v1/locations/{location_id}/current-sample` 查询位置当前样本
- `GET /api/v1/locations/{location_id}/movements` 位置最近 10 条迁入迁出记录

### 样本

- `POST /api/v1/samples` 登记单个样本
- `POST /api/v1/samples/import` 批量导入样本（事务）
- `GET /api/v1/samples/{sample_id}` 查询样本
- `GET /api/v1/samples/by-batch/{batch_id}` 按批次查询
- `GET /api/v1/samples/by-status/{status}` 按状态筛选
- `GET /api/v1/samples/{sample_id}/status-logs` 完整状态日志
- `PUT /api/v1/samples/{sample_id}/status` 更新状态
- `PUT /api/v1/samples/{sample_id}/location` 变更位置

### 异常

- `POST /api/v1/samples/{sample_id}/anomalies` 标记异常
- `POST /api/v1/anomalies/{anomaly_id}/resolve` 解除异常（必须填写 `operator_name` 和 `resolution_note`）
- `GET /api/v1/batches/{batch_id}/anomalies` 按批次查询异常明细

异常字段继续沿用首轮定义（`sample_id`、`issue_type`、`description`、`active`、`created_at`、`resolved_at`），不新增异常状态。同一样本同一 `issue_type` 不能同时存在多个 active 异常，冲突时返回 `duplicate_active_anomaly`。解除异常必须填写解除说明，操作会写入 `resolve_anomaly` 审计事件。

### 批次异常统计

`GET /api/v1/batches/{batch_id}/anomaly-stats` 返回：

- `total_samples` 样本总数
- `samples_with_active_anomaly` 当前存在 active 异常的样本数
- `resolved_anomalies` 已解除异常数
- `archive_blocked_samples` 被异常阻断归档的样本数（等于当前存在 active 异常的样本数）
- `active_anomalies_by_issue_type` 按 `issue_type` 分组的 active 异常数量

### 审计

- `GET /api/v1/audit-events?sample_id={id}&operator_name={name}` 按样本和操作者查询审计事件

### 一致性自检

- `GET /api/v1/consistency-checks` 运行全部一致性自检，返回统一 JSON

该接口不会修改数据，只对历史数据、位置占用和审计链路做只读检查。响应结构：

```json
{
  "passed": true,
  "total_issues": 0,
  "checks": [
    {
      "check_name": "status_log_consistency",
      "passed": true,
      "issue_count": 0,
      "issues": []
    }
  ]
}
```

`checks` 数组按固定顺序包含以下检查：

1. `status_log_consistency`：样本 `current_status` 必须与最后一条 `status_logs.to_status` 一致，且必须存在状态日志。
2. `location_conflicts`：未归档样本不得在同一位置出现多个占用。
3. `active_anomaly_missing_audit`：每个 active 异常必须存在 `mark_anomaly` 审计事件。
4. `archived_samples_release_location`：已归档样本 `location_id` 必须为空。
5. `missing_created_status_log`：每个样本必须有一条 `action=created` 状态日志。
6. `location_change_missing_audit`：`change_location` 状态日志数量必须与对应审计事件数量一致。

任一检查失败时 `passed=false`，每个 issue 包含 `sample_id`、`sample_code`、`location_id`、`anomaly_id`（按适用情况）和 `description`。

### 批量导入事务

`POST /api/v1/samples/import` 对整批样本使用一个数据库事务。出现以下任一情况整批回滚：

- 样本编号为空或导入批次内重复
- 数据库中样本编号已存在
- 样本类型为空
- 初始状态非法
- 指定的位置不存在或已被占用

成功导入时，每个样本会写入一条 `action=created` 的状态日志和一条 `action=create` 的审计事件。

请求示例：

```json
{
  "batch_id": 1,
  "operator_name": "Alice",
  "samples": [
    {
      "sample_code": "S-001",
      "sample_type": "blood",
      "initial_status": "collected",
      "location_id": null
    }
  ]
}
```

## 测试

集成测试覆盖：批次/位置创建、单样本登记、非法初始状态、批量导入事务回滚、批量导入成功日志与审计、状态机跳过阻断、状态日志一致性、异常阻断归档、重复 active 异常、解除审计、按 issue_type 分组统计、批次异常明细、解除异常后归档、位置占用、归档释放位置、位置变更与迁移记录、按批次/状态筛选、一致性自检通过与异常检出、全接口 snake_case 字段和错误响应结构。

```bash
cargo test
```
