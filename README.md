# rust-specimen-chain

实验样本链路追踪服务，面向科研实验室记录样本从采集到归档的完整流转轨迹，支持位置占用校验、异常阻断、审计追踪、事务一致性和交付前自检。

## 技术栈

- **语言**: Rust (edition 2021)
- **Web 框架**: axum 0.7
- **异步运行时**: tokio
- **数据库**: SQLite (通过 sqlx 0.7)
- **序列化**: serde / serde_json
- **时间**: chrono
- **错误处理**: thiserror
- **日志**: tracing / tracing-subscriber

## 模块结构

```
src/
├── main.rs              # 服务入口，监听 0.0.0.0:18101
├── lib.rs               # 库根，公开各模块
├── error.rs             # 统一错误类型与错误响应格式
├── state_machine.rs     # 样本状态机：状态合法性、流转校验
├── db/
│   ├── mod.rs           # 数据库连接池初始化与 schema
│   ├── models.rs        # 数据模型与请求/响应结构体
│   └── repository.rs    # 数据库访问层（CRUD、事务、自检 SQL）
├── services/
│   └── mod.rs           # 业务服务层：位置占用、异常阻断、批量导入事务、自检编排
└── routes/
    └── mod.rs           # HTTP 路由与 handler

tests/
├── common/mod.rs        # 测试工具：启动临时服务（内存 SQLite）
└── api_test.rs          # 端到端 API 集成测试（39 个）
```

## 快速开始

### 运行服务

```bash
cargo run
```

服务默认监听 `http://0.0.0.0:18101`，SQLite 数据库文件为当前目录下的 `specimen_chain.db`（首次启动自动创建表和索引）。

可通过环境变量自定义数据库路径：

```bash
DATABASE_URL="sqlite:/path/to/your.db?mode=rwc" cargo run
```

### 运行测试

```bash
cargo test
```

共 45 个测试（6 个状态机单元测试 + 39 个 API 集成测试）。

## 数据库 Schema

SQLite 文件位置默认为 `./specimen_chain.db`，包含 6 张表：

| 表名 | 用途 |
|---|---|
| `batches` | 样本批次 |
| `locations` | 存放位置（area/freezer/shelf/slot 四元组唯一） |
| `samples` | 样本主表 |
| `status_logs` | 状态流转日志（含 location_id） |
| `anomalies` | 异常标记（同一样本同一 issue_type 仅允许一个 active） |
| `audit_events` | 审计事件（含 location_id） |

所有表在服务首次启动时通过 `CREATE TABLE IF NOT EXISTS` 自动创建，并建立必要索引（含部分唯一索引 `idx_anomalies_active_unique`）。

## 数据模型与字段

所有字段使用 `snake_case`。

### 状态枚举

样本 `current_status` 只允许以下值，按流转顺序排列：

1. `collected` — 已采集
2. `stored` — 已入库
3. `processing` — 处理中
4. `transferred` — 已转移
5. `archived` — 已归档（终态）

### 状态流转规则

- 只能在**相邻状态**间转移，不能跳过关键状态（如 `collected` 不能直接到 `processing`）
- `archived` 为终态，不能再转出
- 支持相邻状态的回退（如 `processing → stored`）
- 更新状态前校验样本 `current_status` 与最后一条状态日志的 `to_status` 一致，不一致返回 `409 STATE_INCONSISTENT`

### 实体字段

- **batches**: `id`, `batch_code`, `project_name`, `owner_name`, `created_at`, `remark`
- **locations**: `id`, `area`, `freezer_code`, `shelf_code`, `slot_code`
- **samples**: `id`, `sample_code`, `batch_id`, `sample_type`, `current_status`, `location_id`, `last_handled_at`
- **status_logs**: `id`, `sample_id`, `from_status`, `to_status`, `action`, `operator_name`, `note`, `location_id`, `created_at`
- **anomalies**: `id`, `sample_id`, `issue_type`, `description`, `active`, `created_at`, `resolved_at`
- **audit_events**: `id`, `entity_type`, `entity_id`, `action`, `operator_name`, `old_value`, `new_value`, `reason`, `location_id`, `created_at`

## 核心业务规则

1. **位置唯一占用**: 同一 `area/freezer_code/shelf_code/slot_code` 同时只能存放一个未归档样本。归档时清空 `location_id` 以释放位置。
2. **异常阻断归档**: 存在 `active` 异常标记的样本无法进入 `archived` 状态，返回 `423 ANOMALY_BLOCKED`。
3. **归档不可变**: 归档样本禁止变更位置、禁止新增 active 异常，返回 `423 ARCHIVED_IMMUTABLE`。
4. **异常去重**: 同一样本同一 `issue_type` 不能同时存在多个 active 异常（数据库部分唯一索引 + 应用层校验）；解除后可重新创建。
5. **异常解除必填说明**: 解除异常时必须提供 `resolution_note`，并写入审计事件。
6. **批量导入事务**: 批量导入在单个事务中执行。任一样本出现以下问题，整批回滚：
   - 样本编号重复（库内重复或批次内重复）
   - 位置不存在
   - 样本类型为空
7. **成功导入时**，每个样本写入 `created` 状态日志和 `create` 审计事件。
8. **位置变更审计**: 每次位置变更写入 `move_out`、`move_in` 和 `change_location` 三条审计事件，`old_value`/`new_value` 包含旧位置和新位置 ID。

## 错误响应格式

所有错误均返回如下 JSON 结构：

```json
{
  "error_code": "VALIDATION_ERROR",
  "message": "validation error: sample_code is required",
  "details": { "field": "sample_code" }
}
```

| error_code | HTTP 状态码 | 触发场景 |
|---|---|---|
| `VALIDATION_ERROR` | 400 | 必填字段为空、位置不存在、解除说明缺失等 |
| `NOT_FOUND` | 404 | 批次/样本/位置/异常不存在 |
| `CONFLICT` | 409 | 编号重复、同类型 active 异常重复 |
| `INVALID_STATE_TRANSITION` | 422 | 状态跳跃、非法状态转移 |
| `STATE_INCONSISTENT` | 409 | current_status 与最后一条日志不一致 |
| `LOCATION_OCCUPIED` | 409 | 目标位置已被其他未归档样本占用 |
| `ANOMALY_BLOCKED` | 423 | 有 active 异常导致无法归档 |
| `ARCHIVED_IMMUTABLE` | 423 | 对已归档样本变更位置或新增异常 |
| `DATABASE_ERROR` | 500 | 数据库内部错误 |
| `INTERNAL_ERROR` | 500 | 其他内部错误 |

## API 接口

所有接口路径以 `/api/v1` 开头，字段统一使用 `snake_case`。

### 批次

| 方法 | 路径 | 说明 |
|---|---|---|
| POST | `/api/v1/batches` | 创建批次 |
| GET | `/api/v1/batches` | 查询批次列表 |
| GET | `/api/v1/batches/:id/stats` | 批次异常统计 |
| GET | `/api/v1/batches/:id/anomalies` | 按批次查询异常明细 |

`GET /batches/:id/stats` 返回：

```json
{
  "batch_id": 1,
  "batch_code": "B001",
  "total_samples": 10,
  "anomalous_samples": 3,
  "active_anomalies": 4,
  "resolved_anomalies": 2,
  "archive_blocked_samples": 1,
  "active_by_issue_type": {
    "contamination": 2,
    "temperature": 1,
    "label": 1
  }
}
```

`GET /batches/:id/anomalies` 返回异常明细数组，每条包含 `anomaly_id`、`sample_id`、`sample_code`、`issue_type`、`description`、`active`、`created_at`、`resolved_at`、`current_status`。

### 位置

| 方法 | 路径 | 说明 |
|---|---|---|
| POST | `/api/v1/locations` | 创建存放位置 |
| GET | `/api/v1/locations/:id/current-sample` | 查询位置详情（当前样本 + 最近 10 条迁入迁出审计事件） |
| GET | `/api/v1/locations/:id/move-records` | 位置最近 10 条迁入迁出状态日志 |

### 样本

| 方法 | 路径 | 说明 |
|---|---|---|
| POST | `/api/v1/samples` | 登记单个样本 |
| POST | `/api/v1/samples/bulk-import` | 批量导入样本（事务） |
| GET | `/api/v1/samples/:id` | 查询样本详情（含批次号和位置信息） |
| PUT | `/api/v1/samples/:id/status` | 更新样本状态 |
| PUT | `/api/v1/samples/:id/location` | 变更样本位置 |
| GET | `/api/v1/samples/:id/logs` | 查看样本完整状态日志 |
| GET | `/api/v1/samples/by-batch/:batch_id` | 按批次查询样本 |
| GET | `/api/v1/samples/by-status/:status` | 按状态筛选样本 |

### 异常

| 方法 | 路径 | 说明 |
|---|---|---|
| POST | `/api/v1/anomalies` | 标记异常 |
| POST | `/api/v1/anomalies/:id/resolve` | 解除异常（resolution_note 必填） |

### 审计

| 方法 | 路径 | 说明 |
|---|---|---|
| GET | `/api/v1/audit-events` | 查询审计事件（支持 `sample_id`、`operator_name` 过滤） |

### 一致性自检

| 方法 | 路径 | 说明 |
|---|---|---|
| GET | `/api/v1/consistency/check` | 运行全部一致性自检 |

自检接口返回：

```json
{
  "checked_at": "2026-08-03T10:00:00+00:00",
  "total_checks": 6,
  "passed_checks": 5,
  "failed_checks": 1,
  "total_issues": 1,
  "checks": [
    {
      "check_name": "state_log_consistency",
      "description": "sample current_status matches last status_log to_status",
      "passed": false,
      "issue_count": 1,
      "issues": [
        {
          "sample_id": 3,
          "sample_code": "S003",
          "current_status": "processing",
          "last_log_to_status": "stored"
        }
      ]
    }
  ]
}
```

6 项自检内容：

| check_name | 检查内容 |
|---|---|
| `state_log_consistency` | 样本 current_status 与最后一条状态日志 to_status 是否一致 |
| `location_conflicts` | 是否存在未归档样本位置冲突（同一位置多个未归档样本） |
| `active_anomaly_audit` | active 异常是否缺少 create 审计事件 |
| `archived_location_release` | 已归档样本是否仍占用位置（location_id 非空） |
| `created_log_presence` | 样本是否缺少 created/register 状态日志 |
| `location_move_audit` | move_in/move_out 状态日志是否缺少对应审计事件 |

## 使用示例

### 创建批次

```bash
curl -X POST http://localhost:18101/api/v1/batches \
  -H "Content-Type: application/json" \
  -d '{"batch_code":"B2026-001","project_name":"基因组研究","owner_name":"张研究员","remark":"第一批"}'
```

### 创建位置

```bash
curl -X POST http://localhost:18101/api/v1/locations \
  -H "Content-Type: application/json" \
  -d '{"area":"A区","freezer_code":"FZ-01","shelf_code":"SH-03","slot_code":"SL-12"}'
```

### 批量导入样本

```bash
curl -X POST http://localhost:18101/api/v1/samples/bulk-import \
  -H "Content-Type: application/json" \
  -d '{
    "batch_id": 1,
    "operator_name": "李实验员",
    "samples": [
      {"sample_code":"S001","sample_type":"血液","location_id":1},
      {"sample_code":"S002","sample_type":"组织","location_id":null}
    ]
  }'
```

### 更新样本状态

```bash
curl -X PUT http://localhost:18101/api/v1/samples/1/status \
  -H "Content-Type: application/json" \
  -d '{"to_status":"stored","action":"store","operator_name":"李实验员","note":"放入冷库"}'
```

### 标记异常

```bash
curl -X POST http://localhost:18101/api/v1/anomalies \
  -H "Content-Type: application/json" \
  -d '{"sample_id":1,"issue_type":"温度异常","description":"存储温度超出范围","operator_name":"质检员"}'
```

### 解除异常

```bash
curl -X POST http://localhost:18101/api/v1/anomalies/1/resolve \
  -H "Content-Type: application/json" \
  -d '{"operator_name":"质检员","resolution_note":"温度恢复正常，已复核样本状态"}'
```

### 查询批次异常统计

```bash
curl http://localhost:18101/api/v1/batches/1/stats
```

### 运行一致性自检

```bash
curl http://localhost:18101/api/v1/consistency/check
```

### 查询审计事件

```bash
# 按样本查询
curl "http://localhost:18101/api/v1/audit-events?sample_id=1"

# 按操作者查询
curl "http://localhost:18101/api/v1/audit-events?operator_name=李实验员"
```

## 设计要点

- **分层清晰**: 路由层 → 服务层（业务规则）→ 数据访问层（SQL/事务）→ 状态机（纯逻辑）
- **事务保障**: 批量导入、位置变更等多步操作使用数据库事务，失败时整体回滚
- **位置占用并发安全**: 通过事务内查询 + 条件更新确保同一位置不会被两个未归档样本占用
- **审计完备**: 所有创建、状态变更、位置变更、异常操作均记录审计事件，包含变更前后的值和位置 ID
- **状态日志关联位置**: status_logs 包含 location_id，可高效查询任一位置的迁入迁出历史
- **异常去重**: 数据库层部分唯一索引 + 应用层校验双重保障同一样本同一 issue_type 的 active 异常唯一
- **归档即释放**: 归档时清空 location_id 并写入 archive_release 审计事件
- **交付前自检**: 6 项一致性检查覆盖状态漂移、位置冲突、审计缺失等常见数据问题
