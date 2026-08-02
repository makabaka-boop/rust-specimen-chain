# rust-specimen-chain

实验样本链路追踪服务，面向实验室记录样本批次、存放位置、状态流转、异常标记、审计事件和一致性自检，重点考察 Rust 后端、SQLite 建模、事务一致性、状态机约束和跨模块扩展能力。

纯后端 REST API：Rust + axum + SQLite（sqlx），默认监听 **18101** 端口，所有接口统一以 `/api/v1` 开头，字段统一 snake_case。

## 运行与测试

```bash
# 启动服务（默认 0.0.0.0:18101；SQLite 数据库文件默认为 ./specimen_chain.db，自动创建）
cargo run

# 环境变量覆盖（PORT 默认 18101，DATABASE_URL 默认 sqlite:specimen_chain.db）
PORT=18101 HOST=0.0.0.0 DATABASE_URL=sqlite:specimen_chain.db cargo run

# 运行全部测试（单元 + 集成，使用内存 SQLite，不影响本地数据）
cargo test
```

## 业务规则

- **状态机**：状态仅允许 `collected -> stored -> processing -> transferred -> archived`，严格顺序流转，不能跳过关键状态；`archived` 为终态。初始状态（登记 / 批量导入）不允许为 `archived`，登记接口固定为 `collected`。
- **状态一致性校验**：状态更新前会校验样本 `current_status` 与最后一条状态日志的 `to_status` 一致，不一致说明历史已被破坏，返回 `STATUS_LOG_MISMATCH` 并拒绝流转。
- **异常阻断**：存在 `active = true` 异常标记的样本不能进入 `archived`（返回 `ACTIVE_ISSUE_BLOCK`），解除后方可归档；已归档样本禁止新增 active 异常标记（返回 `SAMPLE_ARCHIVED`）。
- **异常唯一性**：同一样本同一 `issue_type` 不能同时存在多个 active 异常（返回 `DUPLICATE_ACTIVE_ISSUE`）；解除后可再次创建同类型异常。
- **异常解除留痕**：解除异常必须填写解除人（`operator_name`）与解除说明（`reason`），并写入 `issue_resolved` 审计事件。
- **位置占用**：`area + freezer_code + shelf_code + slot_code` 四元组唯一标识一个位置；同一位置同一时刻只能存放一个未归档样本（应用层校验 + SQLite 部分唯一索引兜底）；样本归档时 `location_id` 置空，位置随之释放；已归档样本禁止再变更位置。
- **位置变更审计**：位置变更必须填写变更原因（`reason` 必填），审计事件包含旧位置、新位置、操作者和变更原因；同时写入位置维度的 `move_in` / `move_out` 审计事件（登记 / 导入迁入、位置变更迁出迁入、归档迁出），作为位置占用历史的审计来源。
- **批量导入事务**：整个导入在单个事务中执行，任一样本编号重复、位置非法 / 被占用、样本类型为空或初始状态非法时**整批回滚**；成功时每个样本写入一条 `created` 状态日志和一条审计事件。
- **全程留痕**：登记、导入、状态更新、位置变更、异常新增 / 解除都会写状态日志（`status_logs`）与审计事件（`audit_events`）；状态日志额外记录 `from_location_id / to_location_id`，用于位置迁入迁出历史。

## 目录结构

```
src/
├── main.rs            # 启动入口：加载配置、建池建表、绑定 18101
├── lib.rs             # 模块导出与 build_app
├── config.rs          # HOST / PORT / DATABASE_URL 配置
├── error.rs           # 统一错误格式 AppError + ApiJson 提取器
├── models.rs          # 实体与请求结构（snake_case）
├── state_machine.rs   # 状态机：状态合法性与顺序流转校验
├── occupancy.rs       # 位置占用校验（LOCATION_NOT_FOUND / LOCATION_OCCUPIED）
├── issue_guard.rs     # 异常阻断（归档前检查 active 异常）
├── validate.rs        # 必填字段校验辅助
├── util.rs            # RFC3339 时间戳
├── consistency.rs     # 一致性自检（6 项检查与问题明细汇总）
├── db/                # 数据库访问层
│   ├── mod.rs         #   连接池 + schema（六张表 + 部分唯一索引）
│   ├── batches.rs / locations.rs / samples.rs
│   ├── logs.rs / issues.rs / audits.rs
├── routes/            # 路由层（/api/v1）
│   ├── mod.rs         #   路由注册 + 未知路由 fallback
│   ├── batches.rs / locations.rs / samples.rs
│   ├── issues.rs / audits.rs / consistency.rs
tests/
└── api_tests.rs       # 集成测试（内存 SQLite + tower oneshot）
```

## 数据表

| 表 | 关键字段 |
|---|---|
| `batches` | `batch_code`(唯一）、`project_name`、`owner_name`、`remark`、`created_at` |
| `locations` | `area`、`freezer_code`、`shelf_code`、`slot_code`（四元组唯一） |
| `samples` | `sample_code`(唯一）、`batch_id`、`sample_type`、`current_status`、`location_id`、`last_handled_at`、`created_at` |
| `status_logs` | `sample_id`、`from_status`、`to_status`、`action`、`operator_name`、`note`、`from_location_id`、`to_location_id`、`created_at` |
| `issue_flags` | `sample_id`、`issue_type`、`description`、`active`、`created_at`、`resolved_at` |
| `audit_events` | `entity_type`、`entity_id`、`action`、`operator_name`、`old_value`、`new_value`、`reason`、`created_at` |

位置占用兜底索引：`CREATE UNIQUE INDEX uq_samples_active_location ON samples(location_id) WHERE location_id IS NOT NULL AND current_status != 'archived'`。

## 接口一览

| 方法 | 路径 | 说明 |
|---|---|---|
| POST | `/api/v1/batches` | 创建批次 |
| GET | `/api/v1/batches/{id}/samples` | 按批次查询样本 |
| GET | `/api/v1/batches/{id}/issues` | 按批次查询异常明细（样本编号、类型、描述、创建/解除时间、当前样本状态） |
| GET | `/api/v1/batches/{id}/issue_stats` | 批次异常统计 |
| POST | `/api/v1/locations` | 创建位置 |
| GET | `/api/v1/locations/{id}/current_sample` | 位置当前未归档样本 + 最近 10 条迁入 / 迁出审计事件（`recent_move_audits`） |
| GET | `/api/v1/locations/{id}/history` | 位置最近 10 条迁入 / 迁出记录 |
| POST | `/api/v1/samples` | 登记单个样本（初始状态 `collected`） |
| POST | `/api/v1/samples/import` | 批量导入样本（事务，整批回滚） |
| GET | `/api/v1/samples?status=...` | 按状态筛选样本（不传返回全部） |
| POST | `/api/v1/samples/{id}/status` | 状态更新（状态机 + 日志一致性校验 + 异常阻断） |
| POST | `/api/v1/samples/{id}/location` | 位置变更（`reason` 必填，写样本与位置双维度审计） |
| GET | `/api/v1/samples/{id}/logs` | 样本完整状态日志 |
| GET | `/api/v1/samples/{id}/audits?operator_name=...` | 按样本（+操作者）查询审计事件 |
| POST | `/api/v1/samples/{id}/issues` | 新增异常标记（同型 active 唯一） |
| POST | `/api/v1/issues/{id}/resolve` | 解除异常标记（解除人 + 解除说明必填） |
| GET | `/api/v1/consistency/check` | 一致性自检（历史数据 / 位置占用 / 审计链路） |

### 一致性自检

`GET /api/v1/consistency/check` 对全量数据执行 6 项检查，返回统一 JSON：`ok`（全部通过）、`total_issues`（问题总数）与 `checks` 数组，每项包含 `name`、`description`、`passed`、`issue_count`、`issues`（问题明细）。

| name | 检查内容 |
|---|---|
| `status_log_consistency` | 样本 `current_status` 与最后一条状态日志的 `to_status` 一致（含日志缺失） |
| `location_conflict` | 同一位置不存在多个未归档样本 |
| `active_issue_missing_audit` | active 异常标记存在对应的 `issue_created` 审计事件 |
| `archived_still_occupying` | 已归档样本已释放位置（`location_id` 为空） |
| `import_missing_created_log` | 批量导入成功的样本存在 `created` 状态日志 |
| `location_change_missing_audit` | 位置迁移日志与 `location_change` 审计事件一一对应 |

响应示例：

```json
{
  "ok": false,
  "total_issues": 1,
  "checks": [
    {
      "name": "status_log_consistency",
      "description": "样本当前状态与最后一条状态日志一致",
      "passed": false,
      "issue_count": 1,
      "issues": [
        {"sample_id": 7, "sample_code": "S-007", "current_status": "processing", "last_log_status": "stored", "last_log_id": 12}
      ]
    }
  ]
}
```

### 批次异常统计字段

`GET /api/v1/batches/{id}/issue_stats` 返回：

| 字段 | 含义 |
|---|---|
| `total_samples` | 批次样本总数 |
| `samples_with_active_issues` | 当前存在 active 异常的样本数 |
| `active_issues` | active 异常标记总数 |
| `resolved_issues` | 已解除异常数 |
| `archival_blocked_samples` | 被异常阻断归档的样本数（已流转到 `transferred` 且存在 active 异常） |
| `active_by_type` | 按 `issue_type` 分组的 active 异常数量 |

### 请求示例

```bash
# 创建批次
curl -X POST localhost:18101/api/v1/batches -H 'content-type: application/json' \
  -d '{"batch_code":"B-001","project_name":"肿瘤标志物研究","owner_name":"张三","remark":"首批"}'

# 创建位置
curl -X POST localhost:18101/api/v1/locations -H 'content-type: application/json' \
  -d '{"area":"冷库A","freezer_code":"F-80-01","shelf_code":"S-02","slot_code":"L-07"}'

# 批量导入（任一失败整批回滚）
curl -X POST localhost:18101/api/v1/samples/import -H 'content-type: application/json' \
  -d '{"batch_id":1,"operator_name":"李四","samples":[
        {"sample_code":"SMK-001","sample_type":"血清","location_id":1},
        {"sample_code":"SMK-002","sample_type":"组织","initial_status":"stored"}]}'

# 状态更新
curl -X POST localhost:18101/api/v1/samples/1/status -H 'content-type: application/json' \
  -d '{"to_status":"stored","operator_name":"李四","note":"入库","reason":"常规入库"}'

# 位置变更
curl -X POST localhost:18101/api/v1/samples/1/location -H 'content-type: application/json' \
  -d '{"location_id":2,"operator_name":"李四","reason":"转移至备用冰箱"}'

# 新增 / 解除异常
curl -X POST localhost:18101/api/v1/samples/1/issues -H 'content-type: application/json' \
  -d '{"issue_type":"破损","description":"管壁裂纹","operator_name":"王五"}'
curl -X POST localhost:18101/api/v1/issues/1/resolve -H 'content-type: application/json' \
  -d '{"operator_name":"王五","reason":"复检通过"}'
```

## 错误响应

所有错误统一格式，HTTP 状态码与 `error_code` 对应：

```json
{"error_code":"LOCATION_OCCUPIED","message":"location 1 is occupied by sample SMK-001","details":{"location_id":1,"occupying_sample_id":3,"occupying_sample_code":"SMK-001"}}
```

| error_code | HTTP | 场景 |
|---|---|---|
| `VALIDATION_ERROR` | 400 | 必填字段为空（含位置变更缺 `reason`、异常解除缺解除人/解除说明）/ 请求体非法 / 新位置与当前位置相同 |
| `INVALID_STATUS` | 400 | 未知状态值 / 非法初始状态 |
| `BATCH_NOT_FOUND` / `SAMPLE_NOT_FOUND` / `LOCATION_NOT_FOUND` / `ISSUE_NOT_FOUND` / `NOT_FOUND` | 404 | 资源或路由不存在 |
| `BATCH_CODE_EXISTS` / `SAMPLE_CODE_EXISTS` / `LOCATION_EXISTS` | 409 | 唯一性冲突 |
| `LOCATION_OCCUPIED` | 409 | 位置已被未归档样本占用（含导入载荷内重复占用） |
| `STATUS_LOG_MISMATCH` | 409 | `current_status` 与最后一条状态日志不一致，历史被破坏 |
| `INVALID_STATUS_TRANSITION` | 409 | 状态跳转非法（`details.allowed_next` 给出唯一允许的后继状态） |
| `ACTIVE_ISSUE_BLOCK` | 409 | 存在 active 异常标记，禁止归档 |
| `DUPLICATE_ACTIVE_ISSUE` | 409 | 同一样本同一 `issue_type` 已存在 active 异常 |
| `SAMPLE_ARCHIVED` | 409 | 已归档样本不能再变更位置或新增 active 异常 |
| `ISSUE_ALREADY_RESOLVED` | 409 | 异常标记重复解除 |
| `INTERNAL_ERROR` | 500 | 内部错误 |
