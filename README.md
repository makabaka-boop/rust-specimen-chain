# rust-specimen-chain

实验样本链路追踪服务。面向科研实验室，记录样本从采集到归档的完整流转轨迹，并追踪存放位置占用、异常阻断和审计来源。纯后端 API，使用 Rust 编写。

## 技术栈

- **语言 / 运行时**：Rust + [tokio](https://tokio.rs)
- **Web 框架**：[axum](https://github.com/tokio-rs/axum) 0.7
- **存储**：SQLite（通过 [sqlx](https://github.com/launchbadge/sqlx) 0.8 访问）
- **序列化**：serde / serde_json，时间使用 chrono（RFC 3339）

## 运行

```bash
cargo run
```

服务监听 **`0.0.0.0:18101`**。数据库文件默认为工作目录下的 `specimen_chain.db`，
可通过环境变量 `SPECIMEN_CHAIN_DB` 覆盖（例如 `sqlite:///tmp/foo.db?mode=rwc`）。
启动时自动建表（幂等）。

## 测试

```bash
cargo test
```

包含 3 个状态机单元测试与 38 个端到端集成测试（每个测试使用独立的临时 SQLite 库）。

## 约定

- 所有接口路径统一以 `/api/v1` 开头。
- 请求 / 响应字段统一使用 `snake_case`。
- 错误响应固定为：

  ```json
  {"error_code": "...", "message": "...", "details": {...}}
  ```

## 数据模型（SQLite）

| 表 | 关键字段 |
| --- | --- |
| `batches` | `batch_code`、`project_name`、`owner_name`、`created_at`、`remark` |
| `samples` | `sample_code`、`batch_id`、`sample_type`、`current_status`、`location_id`、`last_handled_at` |
| `locations` | `area`、`freezer_code`、`shelf_code`、`slot_code` |
| `status_logs` | `sample_id`、`from_status`、`to_status`、`action`、`operator_name`、`note`、`created_at` |
| `issues` | `sample_id`、`issue_type`、`description`、`active`、`created_at`、`resolved_at` |
| `audit_events` | `entity_type`、`entity_id`、`action`、`operator_name`、`old_value`、`new_value`、`reason`、`created_at` |

位置唯一性由 `locations` 的 `(area, freezer_code, shelf_code, slot_code)` 唯一约束保证；
「同一位置同一时刻只能存放一个未归档样本」由 `samples` 上的部分唯一索引
`idx_active_location`（`location_id IS NOT NULL AND current_status != 'archived'`）
与应用层校验双重保证。

## 业务规则

- **状态机**：状态只允许 `collected → stored → processing → transferred → archived`，
  必须逐级前进，不能跳过关键状态、不能回退、不能原地。登记 / 导入时初始状态只能是 `collected`。
- **状态日志一致性**：状态更新时先校验样本 `current_status` 与其最后一条状态日志的
  `to_status` 一致，不一致返回 `STATUS_LOG_INCONSISTENT`，避免样本历史自相矛盾。
- **异常阻断**：样本存在 `active` 异常标记时不能进入 `archived`。
- **归档冻结**：已归档样本禁止再次变更位置（`SAMPLE_ARCHIVED`），也禁止新增 active
  异常（`SAMPLE_ARCHIVED`）。
- **位置占用**：同一位置同一时刻只能存放一个未归档样本；样本**归档后**由状态更新逻辑
  将其 `location_id` 清空（物理释放槽位），位置可被其他样本占用，归档样本不再占位。
- **位置变更审计**：每次位置变更写入一条 `location_move` 审计事件，内容包含旧位置
  (`old_value.location_id`)、新位置 (`new_value.location_id`)、操作者 (`operator_name`)
  和变更原因 (`reason`)。
- **异常唯一**：同一样本、同一 `issue_type` 同时只能有一个 `active` 异常
  （`DUPLICATE_ACTIVE_ISSUE`）。
- **异常解除留痕**：解除异常必须填写解除人 (`operator_name`) 和解除说明 (`reason`)，
  缺失返回 `VALIDATION_ERROR`；解除时将 `issues.active` 置 0、写入 `resolved_at`，
  并写入一条 `resolved` 审计事件（含操作者与解除说明）。复用首轮定义的 `active` /
  `resolved_at` 字段与归档阻断规则，不引入另一套异常状态。
- **批次风险统计** (`GET /batches/:id/issue-stats`)：返回 `total_samples`（样本总数）、
  `total_issues`、`active_issues`、`resolved_issues`（已解除异常数）、
  `samples_with_active_issues`（当前异常样本数）、`archive_blocked_samples`
  （被 active 异常阻断归档的样本数）和 `active_by_type`（按 `issue_type` 分组的 active 数量）。
- **批次异常明细** (`GET /batches/:id/issues`)：逐条返回 `sample_code`、`issue_type`、
  `description`、`created_at`、`resolved_at`、`active` 及样本当前状态 `current_status`。
- **批量导入**：使用事务。任一样本编号重复（含 payload 内部重复）、位置非法 / 被占用、
  样本类型为空或初始状态非法时**整批回滚**；成功导入时每个样本写入一条 `created`
  状态日志和一条 `created` 审计事件。
- **一致性自检**：交付前可调用 `GET /consistency/check`，对历史数据、位置占用和审计链路
  做只读漂移检查（详见下文「一致性自检」）。

## 模块划分

```
src/
├── main.rs            二进制入口：初始化 DB，监听 18101
├── lib.rs             组装 AppState 与路由
├── error.rs           统一错误类型 AppError -> 固定错误响应
├── models.rs          实体行结构与请求 DTO（全部 snake_case）
├── db.rs              连接池与建表 SQL
├── state_machine.rs   状态机：合法状态、逐级流转校验、初始状态校验
├── occupancy.rs       位置占用校验、归档时的 active 异常阻断
└── routes/
    ├── mod.rs         路由表 + 共享 helper（时间戳、审计写入）
    ├── batches.rs     批次创建
    ├── locations.rs   位置创建、按位置查当前样本、迁入迁出记录
    ├── samples.rs     样本登记、批量导入、状态更新、位置变更、查询、状态日志
    ├── issues.rs      异常标记、异常解除、批次异常统计、批次异常明细
    ├── audit.rs       按样本 / 操作者查询审计事件
    └── consistency.rs 交付前一致性自检（6 项只读检查）
```

## 接口一览

所有路径前缀 `/api/v1`。

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| POST | `/batches` | 创建批次 |
| GET | `/batches/:id/samples` | 按批次查询样本 |
| GET | `/batches/:id/issue-stats` | 批次异常统计 |
| GET | `/batches/:id/issues` | 按批次查询异常明细 |
| POST | `/locations` | 创建存放位置 |
| GET | `/locations/:id/current-sample` | 按位置查询当前未归档样本，并附带最近 10 条迁入迁出记录 |
| GET | `/locations/:id/movements` | 位置最近 10 条迁入迁出记录 |
| POST | `/samples` | 登记单个样本 |
| GET | `/samples?status=...` | 按状态筛选样本 |
| POST | `/samples/bulk-import` | 批量导入样本（事务） |
| PUT | `/samples/:id/status` | 状态更新 |
| PUT | `/samples/:id/location` | 位置变更 |
| GET | `/samples/:id/status-logs` | 查看样本完整状态日志 |
| POST | `/samples/:id/issues` | 异常标记 |
| POST | `/issues/:id/resolve` | 异常解除 |
| GET | `/audit?sample_id=&operator_name=` | 按样本 / 操作者查询审计事件 |
| GET | `/consistency/check` | 交付前一致性自检 |

### 示例

创建批次：

```bash
curl -X POST localhost:18101/api/v1/batches \
  -H 'content-type: application/json' \
  -d '{"batch_code":"B1","project_name":"癌症样本库","owner_name":"alice","remark":"一期"}'
```

登记样本：

```bash
curl -X POST localhost:18101/api/v1/samples \
  -H 'content-type: application/json' \
  -d '{"sample_code":"S1","batch_id":1,"sample_type":"blood","location_id":1,"operator_name":"bob"}'
```

批量导入：

```bash
curl -X POST localhost:18101/api/v1/samples/bulk-import \
  -H 'content-type: application/json' \
  -d '{"batch_id":1,"operator_name":"importer","samples":[
        {"sample_code":"I1","sample_type":"blood"},
        {"sample_code":"I2","sample_type":"tissue","location_id":2}
      ]}'
```

状态更新（跳级会被拒绝）：

```bash
curl -X PUT localhost:18101/api/v1/samples/1/status \
  -H 'content-type: application/json' \
  -d '{"to_status":"stored","operator_name":"bob","note":"入库"}'
```

异常标记与解除（解除必须填写解除人和解除说明）：

```bash
# 标记异常
curl -X POST localhost:18101/api/v1/samples/1/issues \
  -H 'content-type: application/json' \
  -d '{"issue_type":"contamination","description":"疑似污染","operator_name":"bob"}'

# 解除异常
curl -X POST localhost:18101/api/v1/issues/1/resolve \
  -H 'content-type: application/json' \
  -d '{"operator_name":"bob","reason":"复检合格"}'
```

审计查询与批次异常统计：

```bash
curl 'localhost:18101/api/v1/audit?sample_id=1&operator_name=bob'
curl localhost:18101/api/v1/batches/1/issue-stats
```

错误响应示例（跳过关键状态）：

```json
{
  "error_code": "INVALID_TRANSITION",
  "message": "cannot move from 'collected' to 'archived'; key states cannot be skipped",
  "details": {"from_status": "collected", "to_status": "archived", "allowed_next": "stored"}
}
```

## 一致性自检

`GET /api/v1/consistency/check` 是交付前的只读自检工具，不修改任何数据。返回统一 JSON：
顶层含 `ok`（是否全部通过）、`total_issues`（问题总数）和 `checks` 数组；数组中每项含
`name`（检查名）、`issue_count`（问题数量）和 `issues`（问题明细）。共 6 项检查：

| name | 含义 |
| --- | --- |
| `status_log_consistency` | 样本 `current_status` 与最后一条状态日志 `to_status` 是否一致 |
| `location_conflict` | 是否存在多个未归档样本占用同一位置 |
| `active_issue_missing_audit` | active 异常是否缺少 `flagged` 创建审计事件 |
| `archived_still_occupying_location` | 已归档样本是否仍占用位置 |
| `sample_missing_created_log` | 样本（含批量导入）是否缺少 `created` 状态日志 |
| `location_move_missing_audit` | 样本存储位置是否与最新位置审计事件一致（位置迁移是否缺审计） |

```bash
curl localhost:18101/api/v1/consistency/check
```

干净数据返回示例：

```json
{
  "ok": true,
  "total_issues": 0,
  "checks": [
    {"name": "status_log_consistency", "issue_count": 0, "issues": []},
    {"name": "location_conflict", "issue_count": 0, "issues": []},
    {"name": "active_issue_missing_audit", "issue_count": 0, "issues": []},
    {"name": "archived_still_occupying_location", "issue_count": 0, "issues": []},
    {"name": "sample_missing_created_log", "issue_count": 0, "issues": []},
    {"name": "location_move_missing_audit", "issue_count": 0, "issues": []}
  ]
}
```

检出漂移时（示例：状态与日志不一致）：

```json
{
  "ok": false,
  "total_issues": 1,
  "checks": [
    {
      "name": "status_log_consistency",
      "issue_count": 1,
      "issues": [
        {"sample_id": 1, "sample_code": "S1", "current_status": "stored", "last_log_status": "collected"}
      ]
    }
  ]
}
```

## 错误码

| error_code | HTTP | 含义 |
| --- | --- | --- |
| `VALIDATION_ERROR` | 400 | 字段缺失 / 为空 / 非法参数 |
| `INVALID_STATUS` | 400 | 目标状态不是合法状态 |
| `INVALID_INITIAL_STATUS` | 400 | 初始状态非 `collected` |
| `NOT_FOUND` | 404 | 实体不存在 |
| `INVALID_TRANSITION` | 409 | 状态流转跳级 / 回退 / 原地 |
| `STATUS_LOG_INCONSISTENT` | 409 | 样本 current_status 与最后一条状态日志不一致 |
| `LOCATION_OCCUPIED` | 409 | 位置已被未归档样本占用 |
| `ACTIVE_ISSUE_BLOCKS_ARCHIVE` | 409 | 存在 active 异常，禁止归档 |
| `DUPLICATE_BATCH_CODE` | 409 | 批次编号重复 |
| `DUPLICATE_SAMPLE_CODE` | 409 | 样本编号重复 |
| `DUPLICATE_LOCATION` | 409 | 位置重复 |
| `DUPLICATE_ACTIVE_ISSUE` | 409 | 同型 active 异常已存在 |
| `ISSUE_ALREADY_RESOLVED` | 409 | 异常已解除 |
| `SAMPLE_ARCHIVED` | 409 | 已归档样本不可再变更位置 / 新增 active 异常 |
| `INTERNAL_ERROR` | 500 | 服务器内部错误 |
