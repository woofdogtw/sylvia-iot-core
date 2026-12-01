# Message Format

## Data Channel

These messages are used from `coremgr` to `data` module(s) with **unicast** and **reliable** queues.

The messages are [Protocol Buffers](https://protobuf.dev/) `DataMsg` defined in [`proto/sylvia-iot-coremgr.proto`](../proto/sylvia-iot-coremgr.proto) with the `application/x-protobuf` content type, and the kind is one of the `kind` fields. The `data` module also accepts JSON messages without content type from previous versions. Messages may have the W3C `traceparent` header (AMQP headers or MQTT 5 user properties) to continue the traces of OpenTelemetry. The Protocol Buffers messages have the same fields as JSON messages with the following differences:

- Field names are in snake case, such as `data_id` for `dataId`.
- Times are milliseconds since the Unix epoch (`int64`) instead of RFC 3339 strings.
- `body` is a JSON object in UTF-8 bytes.

The JSON format is:

    coremgr.data: {
        kind: string,   // operation
        data: object    // data content
    }

### `operation` Kind

- `operation`: HTTP API operation.
    - *string* `dataId`: unique data ID.
    - *string* `reqTime`: request time in RFC 3339 format (from `resTime` and `latencyMs`).
    - *string* `resTime`: response time in RFC 3339 format.
    - *number* `latencyMs`: latency in milliseconds.
    - *number* `status`: response status code.
    - *string* `sourceIp`: client source IP address.
    - *string* `method`: request HTTP method.
    - *string* `path`: request path.
    - *object* `body`: (optional) request body.
    - *string* `userId`: request user ID.
    - *string* `clientId`: request request client ID.
    - *string* `errCode`: (optional) error code.
    - *string* `errMessage`: (optional) error message.
